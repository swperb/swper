#!/bin/zsh
# Packages the desktop app with Tauri's bundler (cargo install tauri-cli --version "^2").
#   desktop/package.sh [LLAMA_DIR]
# LLAMA_DIR: llama-server and the libraries it needs, built for this system (default: the one
# in the Mac dev build). They go inside the package (Contents/Resources/llama on a Mac), where
# the app looks for them. The model is not inside: the app copies it from a .model folder next
# to it, or downloads it on first launch (see installer.rs).
# Settings: bundle.json (shared with CI). SWPER_BUNDLES picks the formats (e.g. app).
# Output: target/release/bundle/ (macOS: .app and .dmg; Linux: .deb and .AppImage; Windows: -setup.exe
# and the setup .exe). On a Mac it signs with SWPER_SIGN_IDENTITY or an Apple Development
# certificate when there is one; a public release needs Developer ID and notarization.
set -e
here=${0:A:h}
root=${here:h}
cd $here
llama=${1:-$root/build/dev/swper.app/Contents/Resources/llama}
[[ -x $llama/llama-server || -x $llama/llama-server.exe ]] || { echo "no llama-server in $llama" >&2; exit 1; }
rm -rf llama && mkdir llama
cp -R $llama/. llama/
case $(uname) in
  Darwin) bundles=app,dmg
          ident=${SWPER_SIGN_IDENTITY:-$(security find-identity -v -p codesigning 2>/dev/null | grep -m1 '"Apple Development' | awk '{print $2}')}
          [[ -n $ident ]] && export APPLE_SIGNING_IDENTITY=$ident ;;
  Linux)  bundles=deb,appimage ;;
  *)      bundles=nsis ;;   # the -setup.exe: what the updater installs
esac
# Source paths are kept in the program for error messages: write them without this computer's
# folders (which contain the username), so nothing personal ships (scripts/privacy_scan.sh checks).
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME/.cargo/registry/src=/cargo --remap-path-prefix=$HOME/.cargo/git=/cargo-git --remap-path-prefix=$HOME/.rustup=/rustup --remap-path-prefix=$root=/swper"
# Built into the app, from this repository on GitHub (each can be overridden, e.g. for a fork):
#   SWPER_UPDATE_FEED  where installed copies look for updates: the latest release's update.json.
#                      Without one, the app never checks for updates.
#   SWPER_ISSUES_URL   where "Report a problem" opens a new issue. Without one, it only saves the report.
# SWPER_NO_UPDATES=1: neither (scripts/self_build.sh: a copy built here must not be replaced by the release).
origin=$(git -C $root remote get-url origin 2>/dev/null || true)
if [[ ${SWPER_NO_UPDATES:-} == 1 ]]; then
  unset SWPER_UPDATE_FEED
elif [[ $origin =~ 'github\.com[:/]([^/]+/[^/.]+)' ]]; then
  : ${SWPER_UPDATE_FEED:=https://github.com/${match[1]}/releases/latest/download/update.json}
  : ${SWPER_ISSUES_URL:=https://github.com/${match[1]}/issues/new}
  export SWPER_UPDATE_FEED SWPER_ISSUES_URL
fi
echo "update feed: ${SWPER_UPDATE_FEED:-none (this build never checks for updates)}" >&2
echo "issue page: ${SWPER_ISSUES_URL:-none (reports are only saved)}" >&2
cargo tauri build --bundles ${SWPER_BUNDLES:-$bundles} --config bundle.json
rm -rf llama
ls -d target/release/bundle/*/* 2>/dev/null
