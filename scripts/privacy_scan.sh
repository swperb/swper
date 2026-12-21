#!/bin/zsh
# Checks a built app (or any folder) before it is shared.
#   scripts/privacy_scan.sh dist/swper.app [extra-term ...]
# Extra terms: words that must never appear (project names, your username, ...).
# Pass them on the command line so they are never written into this repository.
# Exit code 1 if anything is found. Also writes a file manifest next to the app.
set -uo pipefail
TARGET=${1:?app or folder}; shift
TERMS=("$@")
fail=0
say() { print -r -- "$@"; }

say "== file manifest"
MANIFEST="${TARGET:h}/manifest.txt"
(cd "$TARGET" && find . -type f -exec stat -f '%z %N' {} + | sort -k2) > "$MANIFEST"
say "$(wc -l < "$MANIFEST" | tr -d ' ') files, listed in $MANIFEST"

# Only these kinds of files should be in the app.
say "== unexpected file types"
odd=$(grep -vE '\.(html|css|js|dylib|gguf|txt|md|plist|icns|metal|metallib|h)$|/MacOS/swper$|/llama-server$|_CodeSignature/CodeResources$|/PkgInfo$' "$MANIFEST")
if [[ -n $odd ]]; then say "$odd"; fail=1; else say "none"; fi

TEXT=$(find "$TARGET" -type f \( -name '*.html' -o -name '*.css' -o -name '*.js' -o -name '*.txt' -o -name '*.md' -o -name '*.plist' \))
BIN=$(find "$TARGET" -type f \( -name '*.dylib' -o -name 'llama-server' -o -path '*/MacOS/*' \))

check() { # label, grep -E pattern, files...
  local label=$1 pat=$2; shift 2
  local hits; hits=$(grep -nIoE -- "$pat" "$@" 2>/dev/null | head -20)
  if [[ -n $hits ]]; then say "!! $label"; say "$hits"; fail=1; fi
}
ALLOW="${0:A:h}/privacy_allow.txt"   # exact strings from public third-party binaries, reviewed by hand
checkbin() { # label, pattern, files... ; flags whole strings that match, minus the allow list
  local label=$1 pat=$2; shift 2
  local f hits
  for f in "$@"; do
    hits=$(strings -a "$f" | grep -iwE -- "$pat" | grep -vxF -f "$ALLOW" | grep -v '^/Users/runner/' | sort -u | head -8)
    [[ -n $hits ]] && { say "!! $label in ${f:t}"; say "$hits"; fail=1; }
  done
}

say "== secrets and personal data (text files)"
check "private key"       'BEGIN [A-Z ]*PRIVATE KEY' ${(f)TEXT}
check "API key / token"   '(sk-[A-Za-z0-9_-]{20,}|ghp_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{30,})' ${(f)TEXT}
check "email address"     '[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}' ${(f)$(print -l ${(f)TEXT} | grep -v '/licenses/')}
check "home folder path"  '/Users/[A-Za-z0-9._-]+' ${(f)TEXT}

say "== home folder paths baked into binaries"
checkbin "home folder path" '/Users/[A-Za-z0-9._-]+' ${(f)BIN}
say "(paths under /Users/runner/ are from llama.cpp's public GitHub build machine and are allowed)"

say "== your own forbidden terms"
if (( ${#TERMS} )); then
  for t in "${TERMS[@]}"; do
    check "term '$t'" "(^|[^A-Za-z])$t([^A-Za-z]|$)" -i ${(f)TEXT}
    checkbin "term '$t'" "$t" ${(f)BIN}
  done
else say "(none given)"; fi

say "== model file metadata"
for g in $(find "$TARGET" -name '*.gguf'); do
  say "${g:t}: $(shasum -a 256 "$g" | cut -c1-16)…  (compare with the model's public download page)"
done

if (( fail )); then say; say "RESULT: problems found, do not share yet"; exit 1; fi
say; say "RESULT: clean"
