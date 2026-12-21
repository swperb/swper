#!/usr/bin/env bash
# Downloads llama.cpp's prebuilt llama-server for one system (linux-x86_64 or windows-x86_64),
# checks it against the SHA-256 pinned in llama.json, and unpacks it into OUT_DIR with
# llama-server at the top. Used by CI (.github/workflows/desktop.yml); bash, curl and python3.
#   desktop/fetch-llama.sh PLATFORM OUT_DIR
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
platform=${1:?platform}; out=${2:?out dir}
read -r url sha <<<"$(python3 -c 'import json,sys; e=json.load(open(sys.argv[1]))[sys.argv[2]]; print(e["url"], e["sha256"])' "$here/llama.json" "$platform")"
tmp=$(mktemp -d)
file="$tmp/${url##*/}"
curl -fsSL --retry 3 -o "$file" "$url"
got=$(python3 -c 'import hashlib,sys; h=hashlib.sha256(); f=open(sys.argv[1],"rb"); [h.update(c) for c in iter(lambda: f.read(1<<20), b"")]; print(h.hexdigest())' "$file")
[[ $got == "$sha" ]] || { echo "llama.cpp download doesn't match its pinned SHA-256 ($got)" >&2; exit 1; }
mkdir -p "$tmp/x" "$out"
case $file in
  *.zip) python3 -c 'import zipfile,sys; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' "$file" "$tmp/x" ;;
  *) tar -xzf "$file" -C "$tmp/x" ;;
esac
# The archive may hold a folder; take the one with llama-server in it.
srv=$(find "$tmp/x" -type f \( -name llama-server -o -name llama-server.exe \) | head -1)
[[ -n $srv ]] || { echo "no llama-server in the archive" >&2; exit 1; }
cp -R "$(dirname "$srv")/." "$out/"
chmod +x "$out"/llama-server* 2>/dev/null || true
echo "llama.cpp $(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["release"])' "$here/llama.json") for $platform in $out"
