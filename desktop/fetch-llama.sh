#!/usr/bin/env bash
# Downloads llama.cpp's prebuilt llama-server for one system (a key of llama.json, such as
# linux-x86_64, windows-x86_64 or windows-x86_64-cuda), checks every archive against the SHA-256
# pinned there, and unpacks it into OUT_DIR with llama-server at the top. An entry is one archive
# (url, sha256) or several ("archives": the server and, for CUDA, its runtime DLLs), unpacked
# into the same folder. Used by CI (.github/workflows/desktop.yml); bash, curl and python3.
#   desktop/fetch-llama.sh PLATFORM OUT_DIR
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
platform=${1:?platform}; out=${2:?out dir}
archives=$(python3 -c '
import json, sys
e = json.load(open(sys.argv[1]))[sys.argv[2]]
for a in e.get("archives", [e]): print(a["url"], a["sha256"])' "$here/llama.json" "$platform" | tr -d '\r')
# (Python on Windows ends lines with \r\n; Git Bash drops only the last \r, so drop them all.)
tmp=$(mktemp -d)
mkdir -p "$out"
found=
i=0
while read -r url sha; do
  i=$((i + 1))
  file="$tmp/${url##*/}"
  curl -fsSL --retry 3 -o "$file" "$url"
  got=$(python3 -c 'import hashlib,sys; h=hashlib.sha256(); f=open(sys.argv[1],"rb"); [h.update(c) for c in iter(lambda: f.read(1<<20), b"")]; print(h.hexdigest())' "$file" | tr -d '\r')
  [[ $got == "$sha" ]] || { echo "llama.cpp download ${url##*/} doesn't match its pinned SHA-256: got $got, pinned $sha" >&2; exit 1; }
  x="$tmp/x$i"; mkdir -p "$x"
  case $file in
    *.zip) python3 -c 'import zipfile,sys; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' "$file" "$x" ;;
    *) tar -xzf "$file" -C "$x" ;;
  esac
  rm -f "$file"
  # The archive may hold a folder; take the one with llama-server in it. An archive without
  # llama-server (the CUDA runtime) is libraries: they go beside it.
  srv=$(find "$x" -type f \( -name llama-server -o -name llama-server.exe \) | head -1)
  if [[ -n $srv ]]; then cp -R "$(dirname "$srv")/." "$out/"; found=1
  else find "$x" -type f -exec cp {} "$out/" \;
  fi
  rm -rf "$x"
done <<<"$archives"
[[ -n $found ]] || { echo "no llama-server in the archives for $platform" >&2; exit 1; }
chmod +x "$out"/llama-server* 2>/dev/null || true
echo "llama.cpp $(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["release"])' "$here/llama.json") for $platform in $out"
