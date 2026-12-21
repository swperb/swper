# Releasing swper

How a release of the desktop app (`desktop/`, Tauri) is built, signed and published on GitHub
Releases. Everything here works from a fork too: addresses come from the repository's own
`origin`, and nothing personal is written into the repo or the builds.

A release is a set of files attached to a GitHub release tagged `vVERSION`:

| File | What it is | Built by |
|---|---|---|
| `swper-desktop-VERSION.dmg` | The Mac download: signed with Developer ID, notarized, stapled | `desktop/release-mac.sh` on a Mac |
| `swper-desktop-VERSION-macos-aarch64.zip` | The same app, for self-updates | `desktop/release-mac.sh` |
| `*-setup.exe` | Windows installer (preview) | CI, published by `.github/workflows/release.yml` |
| `*.deb`, `*.AppImage` | Linux packages (preview) | CI, published by `release.yml` |
| `update.json` | The update feed: one signed entry per system | `scripts/update_key.swift` |
| `SHA256SUMS` | Checksums of the downloads | `desktop/release-mac.sh` |

The model isn't in any package. On first launch swper downloads it once from the pinned address in
`desktop/models.json` and refuses it unless the size and SHA-256 match.

## One-time setup (the release Mac)

1. **Developer ID certificate.** A *Developer ID Application* certificate in the login keychain
   (Xcode → Settings → Accounts → Manage Certificates). The scripts find it by name;
   `SWPER_SIGN_ID` picks one if there are several.
2. **Notary credentials.** Make an app-specific password at account.apple.com, then store it in
   the keychain under the profile name the scripts use:
   ```bash
   xcrun notarytool store-credentials swper-notary --apple-id <Apple ID> --team-id <team ID>
   ```
   (`SWPER_NOTARY_PROFILE` overrides the name.) Nothing about the account goes in the repo.
3. **The update signing key.** `swift scripts/update_key.swift keygen` writes the private key to
   `~/.swper/update-signing-key` and the public key to `app/update-key.pub`, which is built into
   every copy. **Never commit the private key, and back it up somewhere safe:** without it,
   installed copies can't be updated, and anyone who has it can sign updates. Keep it out of CI.
4. **Your own forbidden words (optional).** `SWPER_PRIVATE_TERMS="word1 word2"` makes the privacy
   scan refuse a build that contains them (your name, machine names, other projects). The scan
   always checks for your username, home paths, emails and secrets.

## Making a release

On the release Mac, one command does all of it:

```bash
scripts/cut_release.sh 0.1.3 --notes "What changed, in a line people see in the app"
```

It sets the version, commits only the version files, pushes the branch and the tag (CI builds
Windows and Linux), builds and notarizes the Mac release from a clean checkout of the tag with
llama.cpp's Mac build pinned in `desktop/llama.json`, signs every system's entry into one
`update.json`, uploads the Mac files, the feed and one `SHA256SUMS`, and makes the release
"latest". It checks first that this Mac has the key, the Developer ID and the notary profile, so
it doesn't tag a release it can't finish. Run it again with the same version to finish one that
stopped partway. `SWPER_SKIP_PUBLISH=1` stops before publishing. The steps it runs, by hand:

1. **Version.** Bump `version` in `desktop/tauri.conf.json` (and `desktop/Cargo.toml`, `VERSION`).
   Updates only install a newer version, so it must go up.
2. **Mac build.** On an Apple Silicon Mac, from a clean checkout of the commit you're releasing:
   ```bash
   desktop/release-mac.sh path/to/llama-bXXXX-bin-macos-arm64/ --notes "What changed"
   ```
   It builds the app with llama.cpp's `llama-server` inside, scans it for private data, signs and
   notarizes it, zips it and adds the signed `desktop-macos-aarch64` entry to `update.json`, then
   makes, signs, notarizes and staples the disk image and checks it the way a downloaded copy is
   checked. Everything lands in `dist/desktop/VERSION/`; nothing is published.
   `SWPER_SKIP_NOTARIZE=1` signs without notarizing, to try the steps out.
3. **Windows and Linux.** Push the version tag:
   ```bash
   git tag v0.1.0 && git push origin v0.1.0
   ```
   The `release` workflow (`.github/workflows/release.yml`) checks the tag matches the version in
   `desktop/tauri.conf.json`, `desktop/Cargo.toml` and `VERSION`, builds the packages with the
   same `desktop` workflow and pinned llama.cpp as every CI run, and attaches the `-setup.exe`,
   `.deb` and `.AppImage` to the release for that tag, with a `SHA256SUMS` covering every
   file on it. If the release doesn't exist yet it is made as a **prerelease**, so it can't become
   "latest" before the Mac build is on it; if it exists (a draft you made from the Mac), the files
   are added and its `SHA256SUMS` is merged, and its draft state is left to you. To redo a tag:
   Actions → release → Run workflow. They aren't code-signed yet, so Windows SmartScreen and some
   Linux desktops warn on first open: label them previews. To let them update themselves, add
   their entries to the same feed (the key never leaves the Mac, so CI can't):
   ```bash
   swift scripts/update_key.swift add dist/desktop/VERSION/update.json desktop-windows-x86_64 VERSION path/to/swper_VERSION_x64-setup.exe https://github.com/OWNER/REPO/releases/download/vVERSION/swper_VERSION_x64-setup.exe
   swift scripts/update_key.swift verify dist/desktop/VERSION/update.json
   ```
4. **Check before publishing.** Install the dmg on a Mac (drag to Applications, open: no warning),
   check `spctl --assess --type execute -v /Applications/swper.app` says *Notarized Developer ID*,
   and run the evals against that build (`EVAL.md`).
5. **Publish** as a draft first, look at it on GitHub, then publish:
   First bring the Windows and Linux files up beside the Mac ones and checksum all of them, so
   `SHA256SUMS` covers every download:
   ```bash
   cd dist/desktop/VERSION
   find ci -type f \( -name '*-setup.exe' -o -name '*.deb' -o -name '*.AppImage' \) -exec cp {} . \;
   shasum -a 256 *.dmg *.zip *-setup.exe *.deb *.AppImage > SHA256SUMS
   gh release create vVERSION --draft --title "swper VERSION" --notes-file NOTES.md \
     *.dmg *.zip *-setup.exe *.deb *.AppImage update.json SHA256SUMS
   gh release edit vVERSION --draft=false
   ```
   The notes should repeat the Windows step from the README: the installer isn't code-signed,
   so SmartScreen asks once (**More info → Run anyway**).
   Publishing makes it "latest", which is what installed copies and the download link use.

## Where things point

- **Updates.** Builds check `https://github.com/OWNER/REPO/releases/latest/download/update.json`,
  where OWNER/REPO comes from the checkout's `origin` (`desktop/package.sh`) or, in CI, from
  `github.repository`. `SWPER_UPDATE_FEED` overrides it (a fork, a mirror). The feed is a plain
  public file; the request carries nothing about the person. An update installs only if its
  entry is signed with the update key, is newer, and its size and SHA-256 match; on a Mac it must
  also be signed by the same Developer ID team and pass Gatekeeper.
- **Download button.** Link to `https://github.com/OWNER/REPO/releases/latest`, or straight to the
  dmg: `https://github.com/OWNER/REPO/releases/latest/download/swper-desktop-VERSION.dmg` (the
  name has the version in it, so the releases page is the link that never goes stale).

## Open-source checklist

Before the repository (or a fresh public copy of it) goes public:

- [ ] The history has nothing private in it. `git log --format='%an %ae'` shows who wrote each
      commit; use your GitHub no-reply address (`git config user.email`). A fresh repository with
      one first commit is the simplest way to start from a clean history.
- [ ] `scripts/privacy_scan.sh` passes on the release build, with your `SWPER_PRIVATE_TERMS`.
- [ ] No keys or credentials are tracked: the update signing key, `~/.swper/build.env`, notary
      passwords and Google client secrets stay outside the repo. `.gitignore` covers `dist/`,
      `build/` and `benchmarks/`.
- [ ] `SECURITY.md` is in place, and **Settings → Security → Private vulnerability reporting** is on.
- [ ] Issues and Discussions are on; the issue templates are in `.github/ISSUE_TEMPLATE`.
- [ ] Licenses: `LICENSE` (Apache-2.0) and `licenses/` (NOTICE, Qwen, llama.cpp) ship in every
      package.
- [ ] The repository is public before the first release is announced: releases of a private
      repository can't be downloaded by anyone else, and installed copies couldn't update.
