#!/bin/zsh
# Cuts a release of the desktop app in one step, on the release Mac:
#   scripts/cut_release.sh VERSION --notes "What changed, in one line people see in the app"
# 1. checks this Mac can finish the release before anything is published (key, Developer ID,
#    notary profile, gh), then sets VERSION in VERSION, desktop/tauri.conf.json,
#    desktop/Cargo.toml and desktop/Cargo.lock, commits only those, pushes the branch and the
#    tag vVERSION. The tag starts CI's release workflow: the Windows and Linux packages.
# 2. builds the Mac release from a clean checkout of the tag (desktop/release-mac.sh), with
#    llama.cpp's Mac build pinned in desktop/llama.json, while CI builds the others.
# 3. waits for CI, downloads its packages, checks them against the release's SHA256SUMS and
#    signs their entries into the same update.json as the Mac's (the key never leaves this Mac).
# 4. uploads the disk image, update zip, update.json and the merged SHA256SUMS, then makes the
#    release "latest". Installed copies only see it then, with every system's entry in place.
# It can be run again with the same VERSION: steps that are done (version set, tag pushed, Mac
# build in dist/desktop/VERSION/) are skipped. Other uncommitted work in the checkout is left
# alone and isn't part of the release; the release is the tag.
# SWPER_SKIP_PUBLISH=1 stops before step 4, leaving everything in dist/desktop/VERSION/.
set -euo pipefail
root=${0:A:h:h}; cd $root
version=""; notes=""
while (( $# )); do case $1 in
  --notes) notes=$2; shift 2;;
  -*) echo "unknown option $1" >&2; exit 2;;
  *) version=$1; shift;;
esac; done
[[ $version =~ '^[0-9]+\.[0-9]+\.[0-9]+$' ]] || { echo "usage: scripts/cut_release.sh VERSION --notes \"what changed\"" >&2; exit 2; }
[[ -n $notes ]] || { echo "--notes is required: it's what people see when the app offers the update" >&2; exit 2; }
tag=v$version
out=$root/dist/desktop/$version
origin=$(git remote get-url origin)
[[ $origin =~ 'github\.com[:/]([^/]+/[^/.]+)' ]] || { echo "origin isn't on GitHub" >&2; exit 1; }
repo=${match[1]}
base=https://github.com/$repo/releases/download/$tag

echo "== checking this Mac can finish a release"
[[ $(uname -m) == arm64 ]] || { echo "the Mac build needs Apple Silicon" >&2; exit 1; }
[[ -f ~/.swper/update-signing-key || -n ${SWPER_UPDATE_KEY:-} ]] || { echo "no update signing key" >&2; exit 1; }
security find-identity -v -p codesigning | grep -q "Developer ID Application" || { echo "no Developer ID Application certificate" >&2; exit 1; }
[[ -n ${SWPER_SKIP_NOTARIZE:-} ]] || xcrun notarytool history --keychain-profile "${SWPER_NOTARY_PROFILE:-swper-notary}" >/dev/null \
  || { echo "no notary credentials (RELEASING.md, one-time setup)" >&2; exit 1; }
gh auth status >/dev/null 2>&1 || { echo "gh isn't signed in" >&2; exit 1; }
if gh release view $tag -R $repo --json assets -q '.assets[].name' 2>/dev/null | grep -qx "swper-desktop-$version.dmg"; then
  echo "$tag already has its Mac build: it's out" >&2; exit 1
fi

echo "== version $version"
files=(VERSION desktop/tauri.conf.json desktop/Cargo.toml desktop/Cargo.lock)
if git rev-parse -q --verify refs/tags/$tag >/dev/null || git ls-remote --exit-code --tags origin $tag >/dev/null 2>&1; then
  git fetch -q origin tag $tag 2>/dev/null || true
  echo "$tag exists; not changing the version"
else
  [[ -z $(git status --porcelain -- $files) ]] || { echo "uncommitted changes in the version files: $files" >&2; exit 1; }
  branch=$(git symbolic-ref --short HEAD)
  python3 - $version <<'EOF'
import json, re, sys
v = sys.argv[1]
def sub(path, pattern, new):
    s = open(path).read()
    t, n = re.subn(pattern, new, s, count=1, flags=re.M)
    if n != 1: sys.exit(f"couldn't find the version in {path}")
    open(path, "w").write(t)
sub("VERSION", r"^\d+\.\d+\.\d+$", v)
sub("desktop/tauri.conf.json", r'^(  "version": )"[^"]+"', rf'\g<1>"{v}"')
sub("desktop/Cargo.toml", r'^(\[package\]\n(?:(?!\[).*\n)*?version = )"[^"]+"', rf'\g<1>"{v}"')
sub("desktop/Cargo.lock", r'^(name = "swper-desktop"\nversion = )"[^"]+"', rf'\g<1>"{v}"')
EOF
  (cd desktop && cargo metadata --offline --locked --format-version 1 >/dev/null)
  git commit -q -m "swper $version" -- $files
  git tag $tag
  git push -q origin $branch
  git push -q origin $tag
  echo "pushed $branch and $tag; CI is building Windows and Linux"
fi

echo "== Mac build"
mkdir -p $out
dmg=swper-desktop-$version.dmg; zip=swper-desktop-$version-macos-aarch64.zip
if [[ -f $out/$dmg && -f $out/$zip && -f $out/update.json ]]; then
  echo "already built in $out"
else
  wt=$(mktemp -d)/swper-$version
  git worktree add -q --detach $wt $tag
  trap 'git -C $root worktree remove --force $wt 2>/dev/null || true' EXIT
  $root/desktop/fetch-llama.sh macos-aarch64 $wt/build/llama-mac
  # The app needs llama-server and its libraries; llama.cpp's other tools stay out of it
  # (its license ships in licenses/).
  find $wt/build/llama-mac -mindepth 1 ! -name llama-server ! -name '*.dylib' -exec rm -rf {} +
  rm -rf $wt/dist/desktop/$version
  (cd $wt && desktop/release-mac.sh $wt/build/llama-mac)
  cp $wt/dist/desktop/$version/{$dmg,$zip,update.json,SHA256SUMS} $out/
fi

echo "== Windows and Linux (CI)"
run=""
for i in {1..60}; do
  run=$(gh run list -R $repo --workflow release.yml --limit 20 --json databaseId,headBranch \
        -q "[.[] | select(.headBranch == \"$tag\")][0].databaseId // empty")
  [[ -n $run ]] && break; sleep 10
done
[[ -n $run ]] || { echo "CI's release run for $tag didn't start" >&2; exit 1; }
gh run watch $run -R $repo --exit-status --interval 30 >/dev/null || { echo "CI's release run failed: gh run view $run -R $repo" >&2; exit 1; }
ci=$out/ci; rm -rf $ci; mkdir -p $ci
gh release download $tag -R $repo -D $ci -p '*-setup.exe' -p '*.AppImage' -p '*.deb' -p SHA256SUMS
(cd $ci && shasum -a 256 -c --ignore-missing SHA256SUMS)
exe=$(print -l $ci/*-setup.exe | head -1); appimage=$(print -l $ci/*.AppImage | head -1)
swift scripts/update_key.swift add $out/update.json desktop-windows-x86_64 $version $exe $base/${exe:t}
swift scripts/update_key.swift add $out/update.json desktop-linux-x86_64 $version $appimage $base/${appimage:t}
python3 - $out/update.json "$notes" <<'EOF'
import json, sys
f = json.load(open(sys.argv[1])); f["notes"] = sys.argv[2]
json.dump(f, open(sys.argv[1], "w"), indent=2, sort_keys=True)
EOF
swift scripts/update_key.swift verify $out/update.json
# One SHA256SUMS for every download: CI's lines and the Mac's.
awk '!seen[$2]++' $out/SHA256SUMS $ci/SHA256SUMS > $out/SHA256SUMS.all && mv $out/SHA256SUMS.all $out/SHA256SUMS

if [[ -n ${SWPER_SKIP_PUBLISH:-} ]]; then echo "== not published (SWPER_SKIP_PUBLISH): $out"; exit 0; fi
echo "== publishing $tag"
gh release upload $tag -R $repo --clobber $out/$dmg $out/$zip $out/SHA256SUMS
gh release upload $tag -R $repo --clobber $out/update.json   # last: the feed points at files already there
gh release edit $tag -R $repo --draft=false --prerelease=false --latest >/dev/null
sleep 5
served=$(curl -fsSL https://github.com/$repo/releases/latest/download/update.json | python3 -c '
import json, sys; f = json.load(sys.stdin); print(f["version"], " ".join(sorted(f["platforms"])))')
echo "the update feed now serves: $served"
[[ $served == "$version desktop-linux-x86_64 desktop-macos-aarch64 desktop-windows-x86_64" ]] || { echo "!! the feed isn't what was published" >&2; exit 1; }
echo "== swper $version is out: https://github.com/$repo/releases/tag/$tag"
