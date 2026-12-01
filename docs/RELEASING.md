# Releasing Darkrune

Pushing a `vX.Y.Z` tag runs [`.github/workflows/release.yml`](../.github/workflows/release.yml), which:

1. Runs fmt/clippy/tests plus the release-tooling tests (`python3 -m unittest discover -s scripts/tests`).
2. Builds `darkrune` + `dr`, fetches the pinned Sparkle framework (`scripts/fetch_sparkle.sh`, SHA-256 checked).
3. Packages, signs, and notarizes with [`scripts/package_macos.sh`](../scripts/package_macos.sh):
   `Darkrune.app` (with `Contents/MacOS/dr` and `Contents/Frameworks/Sparkle.framework`), the DMG, the tarball,
   and the **Sparkle update zip** `Darkrune-vX.Y.Z-macos-arm64.zip`, which is EdDSA-signed into `dist/sparkle-sign.txt`.
4. Creates the GitHub Release (tags containing `-`, e.g. `v0.5.0-rc.1`, become **prereleases**).
5. **Stable tags only:**
   - Adds the version to `appcast.xml` on the `gh-pages` branch, served at
     `https://sambitcreate.github.io/darkrune/appcast.xml`. That URL is baked into every shipped app (`SUFeedURL`), so **never change it**.
   - Renders `Casks/darkrune.rb` with [`scripts/cask.py`](../scripts/cask.py) and pushes it to `sambitcreate/homebrew-tap`.

Re-running the workflow for the same tag is safe: the appcast item for that version is replaced and the cask commit is skipped if nothing changed.

## Secrets

| Secret | Used for | Notes |
|---|---|---|
| `MACOS_CERT_P12_BASE64`, `MACOS_CERT_PASSWORD` | Developer ID signing | existing |
| `ASC_KEY_ID`, `ASC_ISSUER_ID`, `ASC_PRIVATE_KEY_BASE64` | notarization | existing |
| `SPARKLE_ED_PRIVATE_KEY` | `sign_update --ed-key-file` | the exported EdDSA private key (one line, base64) |
| `HOMEBREW_TAP_TOKEN` | pushing to `sambitcreate/homebrew-tap` | fine-grained PAT: Contents read/write on that repo only. **Expires: _record date here_** |

Without `SPARKLE_ED_PRIVATE_KEY` or `HOMEBREW_TAP_TOKEN` the release still publishes, but the workflow emits a warning and skips the appcast or the cask. A **signed** build fails if `packaging/sparkle/ed25519_public_key.txt` is empty, because shipping an app without a verifiable update key would strand its users.

## One-time setup

1. **EdDSA keys.** Run `scripts/fetch_sparkle.sh`, then run these one at a time (zsh does not treat a pasted `#` as a comment, so the blocks hold commands only).

   Create the key in your login keychain (allow the keychain prompt):
   ```bash
   target/sparkle/bin/generate_keys
   ```
   Upload the private key as a repo secret, via a private temp file that is wiped afterwards:
   ```bash
   KEYDIR="$(mktemp -d)" && target/sparkle/bin/generate_keys -x "$KEYDIR/sparkle_ed.key" && gh secret set SPARKLE_ED_PRIVATE_KEY --repo sambitcreate/darkrune < "$KEYDIR/sparkle_ed.key"; rm -rfP "$KEYDIR"
   ```
   Write the public key into the repo, then commit it:
   ```bash
   target/sparkle/bin/generate_keys -p > packaging/sparkle/ed25519_public_key.txt
   ```
   **Back the private key up (e.g. 1Password).** If it is lost, installed copies can never verify another update.
2. **GitHub Pages.** Create an orphan `gh-pages` branch containing `appcast.xml` (copy of `packaging/sparkle/appcast.empty.xml`) and `.nojekyll`, then set Settings → Pages → source `gh-pages` / root. Check it with `curl -fsS https://sambitcreate.github.io/darkrune/appcast.xml`.
3. **Homebrew tap.** Create the public repo `sambitcreate/homebrew-tap`, then set `HOMEBREW_TAP_TOKEN`. Users install with `brew install --cask sambitcreate/tap/darkrune`.

## Operations

- **Pull a bad release from auto-update:** delete its `<item>` from `appcast.xml` on `gh-pages` and push. Then ship a fixed, higher version. Sparkle never downgrades.
- **Rotate the EdDSA key:** ship one release signed with the **old** key whose Info.plist carries the **new** `SUPublicEDKey`. Only then switch the secret.
- **Versioning:** `CFBundleVersion` = `CFBundleShortVersionString` = tag without `v`. Every release must be strictly higher than the previous one.
- **v0.4.0 is the first Sparkle-enabled build.** Users on ≤ v0.3.0 must install it manually once.
- Lint the cask locally: render it with `scripts/cask.py`, copy it into a scratch tap (`brew tap-new --no-git you/scratch`), and run `brew style --cask you/scratch/darkrune`.
