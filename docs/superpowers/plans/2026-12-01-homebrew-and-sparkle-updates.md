# Homebrew Cask + Sparkle 2 Auto-Updates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every stable GitHub release of Darkrune automatically reaches existing users, both through an in-app Sparkle 2 updater ("Check for Updates…" plus daily background checks) and through `brew upgrade` from a `sambitcreate/tap` Homebrew cask.

**Architecture:** The release workflow keeps building, signing and notarizing `Darkrune.app`. It now also embeds a pinned `Sparkle.framework` and ships a signed `.zip` of the stapled app. CI then signs that zip with an EdDSA key and adds an item to `appcast.xml`, published on GitHub Pages (`gh-pages` branch). Last, CI renders the Homebrew cask and pushes it to the tap repo. The app loads Sparkle at runtime through `objc2` (no link-time dependency), so `cargo run` / `--snap` builds without the framework still work, with the updater disabled.

**Tech Stack:** Rust 2024 + `objc2` 0.6 / `objc2-foundation` 0.3 (same versions Rune already uses), Sparkle 2.10.1, Python 3 (stdlib only) for appcast/cask rendering, GitHub Actions, GitHub Pages, Homebrew cask DSL.

**Spec:** No separate spec file. The design decisions below are the spec, agreed in the planning conversation (2026-12-01): the user chose "Homebrew + Sparkle 2".

## Design Decisions (the spec)

1. **Feed URL (permanent; baked into every shipped app):** `https://sambitcreate.github.io/darkrune/appcast.xml`, served by GitHub Pages from the `gh-pages` branch of `sambitcreate/darkrune`. CI pushes to it with the default `GITHUB_TOKEN`.
2. **Update payload:** `Darkrune-v<ver>-macos-arm64.zip`, made with `ditto -c -k --sequesterRsrc --keepParent Darkrune.app …` **after** stapling. It is uploaded to the same GitHub Release as the DMG. Enclosure URLs always point at the tagged asset URL (`…/releases/download/v<ver>/…`), never at `latest`.
3. **Signing:** EdDSA (`SUPublicEDKey` in Info.plist, private key in the `SPARKLE_ED_PRIVATE_KEY` repo secret) plus the existing Developer ID signing and notarization. Signed feeds (`SURequireSignedFeed`) and delta updates are out of scope for v1.
4. **Channels:** stable only. Tags containing `-` (e.g. `v0.5.0-rc.1`) still build a GitHub Release but do **not** touch the appcast or the cask.
5. **Versioning:** `CFBundleVersion` = `CFBundleShortVersionString` = tag without `v` (e.g. `0.4.0`), as today. `sparkle:version` uses the same string.
6. **Sparkle runtime:** loaded with `NSBundle` from `Contents/Frameworks/Sparkle.framework`; `SPUStandardUpdaterController initWithStartingUpdater:YES updaterDelegate:nil userDriverDelegate:nil`. Non-sandboxed app, so `XPCServices` is removed from the embedded framework.
7. **Info.plist defaults:** `SUEnableAutomaticChecks` = `true` (no second-launch prompt), `SUScheduledCheckInterval` = `86400`, `SUAutomaticallyUpdate` not set (Sparkle offers the user the "install automatically" choice), `SUVerifyUpdateBeforeExtraction` = `true`.
8. **Opt-out:** env var `DARKRUNE_DISABLE_UPDATER=1`, plus `--snap` / `--scene` runs, never start Sparkle.
9. **`dr` CLI:** also shipped inside the bundle at `Darkrune.app/Contents/MacOS/dr`, so Sparkle updates it with the app. The cask links it onto `PATH`. The standalone `dr` in the tarball stays.
10. **Homebrew:** separate public repo `sambitcreate/homebrew-tap`, file `Casks/darkrune.rb`, with `auto_updates true`. CI pushes the rendered cask with a fine-grained PAT in the `HOMEBREW_TAP_TOKEN` secret (contents: write on that repo only). Users run `brew install --cask sambitcreate/tap/darkrune`.

## Global Constraints

- Sparkle version pinned to `2.10.1`, tarball `https://github.com/sparkle-project/Sparkle/releases/download/2.10.1/Sparkle-2.10.1.tar.xz`, SHA-256 `1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27`.
- Bundle id stays `com.sambitcreate.darkrune`; `LSMinimumSystemVersion` stays `14.0`. Appcast items use `<sparkle:minimumSystemVersion>14.0</sparkle:minimumSystemVersion>` and `<sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>`.
- Sparkle helpers are signed inside-out, never with `--deep`, in this order: `Versions/B/Autoupdate`, `Versions/B/Updater.app`, then `Sparkle.framework`, then `Contents/MacOS/dr`, `Contents/MacOS/darkrune`, then the `.app`. All use `-o runtime --timestamp`.
- Python scripts use only the stdlib and run on both macOS and the Linux CI (`python3 -m unittest discover -s scripts/tests`).
- Rust verification, per AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --release -- -D warnings`, `cargo test --workspace --release`.
- The updater is app infrastructure, not a develop parameter. It does **not** go into `SCALAR_PARAMS` / `RecipePatch` / MCP tools (the GUI↔CLI↔MCP rule covers develop parameters, presets, geometry and tools).
- Never commit Sparkle binaries, keys, or `dist/`. The framework is fetched into `target/sparkle/` (already ignored via `/target`).

## Review Focus

1. **Dev build outside a bundle** (`cargo run -p darkrune`): the updater reports `NotInAppBundle`, the "Check for Updates…" item is disabled, and nothing crashes. Covered by `sparkle_framework_path_none_outside_bundle` (Task 1).
2. **Headless `--snap` / `--scene` renders:** Sparkle must never start, so snapshots stay deterministic and no update UI appears in CI. Covered by `start_decision_headless_is_disabled` (Task 1).
3. **Re-running the release for the same tag** (`workflow_dispatch`): the appcast must replace that version's item, not duplicate it, and the cask render must be byte-identical. Covered by `add_item_replaces_same_version` (Task 5) and `render_is_deterministic` (Task 6).
4. **Prerelease tag (`v0.5.0-rc.1`):** no appcast or cask change. Covered by `is_stable_tag` tests (Task 5) and the workflow `if:` gate (Task 7).
5. **`dr` reached through the Homebrew symlink** (`/opt/homebrew/bin/dr open photo.cr3`): it must find the sibling `darkrune` GUI by resolving the symlink. Covered by `sibling_gui_resolves_symlinked_exe` (Task 3).

---

### Task 1: `updater` module (Sparkle runtime bridge)

**Files:**
- Create: `crates/app/src/updater.rs`
- Modify: `crates/app/src/main.rs` (add `mod updater;`)
- Modify: `Cargo.toml` (workspace deps: `objc2 = "0.6"`, `objc2-foundation = { version = "0.3", default-features = false, features = ["std", "NSBundle", "NSString"] }`)
- Modify: `crates/app/Cargo.toml` (macOS target deps: `objc2.workspace = true`, `objc2-foundation.workspace = true`)

**Interfaces:**
- Produces:
  - `pub enum DisableReason { Headless, EnvOptOut, NotInAppBundle, FrameworkMissing, LoadFailed, NotMainThread, UnsupportedPlatform }` (derive `Debug, Clone, Copy, PartialEq, Eq`)
  - `pub fn start_decision(headless: bool, env_opt_out: Option<&str>) -> Result<(), DisableReason>`: `Err(Headless)` if headless; `Err(EnvOptOut)` if env is `Some("1")` or `Some("true")`; otherwise `Ok(())`.
  - `pub fn sparkle_framework_path(exe: &Path) -> Option<PathBuf>`: returns `<X>.app/Contents/Frameworks/Sparkle.framework` only when `exe` is `<X>.app/Contents/MacOS/<bin>` (path shape only, no filesystem check).
  - `pub fn start(headless: bool) -> Result<(), DisableReason>`: reads `DARKRUNE_DISABLE_UPDATER` and `std::env::current_exe()`, checks the framework exists, loads it, creates the controller, and keeps it in a `thread_local!` `OnceCell<Retained<AnyObject>>`. Idempotent. On non-macOS it returns `Err(UnsupportedPlatform)`.
  - `pub fn check_for_updates()`: sends `checkForUpdates:` with a nil sender to the stored controller; a no-op if not started.

- [ ] **Step 1: Write failing tests** in `updater.rs` `#[cfg(test)] mod tests`:

```rust
#[test]
fn sparkle_framework_path_inside_bundle() {
    let exe = Path::new("/Applications/Darkrune.app/Contents/MacOS/darkrune");
    assert_eq!(
        sparkle_framework_path(exe),
        Some(PathBuf::from("/Applications/Darkrune.app/Contents/Frameworks/Sparkle.framework"))
    );
}
#[test]
fn sparkle_framework_path_none_outside_bundle() {
    assert_eq!(sparkle_framework_path(Path::new("/repo/target/release/darkrune")), None);
    assert_eq!(sparkle_framework_path(Path::new("/x/Contents/MacOS/darkrune")), None); // parent of Contents is not *.app
}
#[test]
fn start_decision_headless_is_disabled() {
    assert_eq!(start_decision(true, None), Err(DisableReason::Headless));
}
#[test]
fn start_decision_env_opt_out() {
    assert_eq!(start_decision(false, Some("1")), Err(DisableReason::EnvOptOut));
    assert_eq!(start_decision(false, Some("true")), Err(DisableReason::EnvOptOut));
    assert_eq!(start_decision(false, Some("0")), Ok(()));
    assert_eq!(start_decision(false, None), Ok(()));
}
```

- [ ] **Step 2: Run and confirm they fail:** `cargo test -p darkrune --release updater::` → compile error (module/functions missing).

- [ ] **Step 3: Implement** the interfaces above. The macOS `start` body is the only non-obvious part:

```rust
let Some(mtm) = objc2::MainThreadMarker::new() else { return Err(DisableReason::NotMainThread) };
let fw = sparkle_framework_path(&std::env::current_exe().map_err(|_| DisableReason::NotInAppBundle)?)
    .ok_or(DisableReason::NotInAppBundle)?;
if !fw.exists() { return Err(DisableReason::FrameworkMissing) }
let bundle = NSBundle::bundleWithPath(&NSString::from_str(&fw.to_string_lossy())).ok_or(DisableReason::LoadFailed)?;
if !bundle.load() { return Err(DisableReason::LoadFailed) }
let cls = AnyClass::get(c"SPUStandardUpdaterController").ok_or(DisableReason::LoadFailed)?;
// alloc + initWithStartingUpdater:YES updaterDelegate:nil userDriverDelegate:nil → Retained<AnyObject>
```

Log the outcome once with `eprintln!("darkrune: updater {status:?}")`, following the app's existing stderr logging.

- [ ] **Step 4: Run tests** with `cargo test -p darkrune --release updater::` → 4 passed.

- [ ] **Step 5: Commit:** `git commit -m "feat(app): add runtime-loaded Sparkle 2 updater bridge"`

---

### Task 2: Wire the updater into launch and the app menu

**Files:**
- Modify: `crates/app/src/state.rs` (field `pub updater_available: bool`, default `false`, next to `show_about` ~1445/1766)
- Modify: `crates/app/src/state_settings.rs:277` (`menu_state_hash` hashes `updater_available`)
- Modify: `crates/app/src/menu.rs:195` (new item right after `app-about`)
- Modify: `crates/app/src/main.rs` (`app.init` closure, ~line 3320)

**Interfaces:**
- Consumes: `updater::start(headless: bool) -> Result<(), DisableReason>`, `updater::check_for_updates()` (Task 1).
- Produces: menu item id `"app-check-updates"`, title `"Check for Updates…"`.

- [ ] **Step 1: Write failing test** in `menu.rs` tests:

```rust
#[test]
fn updater_availability_changes_menu_hash() {
    let mut s = AppState::default();
    assert!(!s.updater_available);
    let before = s.menu_state_hash();
    s.updater_available = true;
    assert_ne!(before, s.menu_state_hash());
}
```

- [ ] **Step 2: Run** `cargo test -p darkrune --release updater_availability_changes_menu_hash` → FAIL (no field).

- [ ] **Step 3: Implement:**
  - Add the field and hash it.
  - In `build_menu_items`, insert `MenuItem::new("Check for Updates…", |_: &mut AppState, _| crate::updater::check_for_updates()).id("app-check-updates").enabled(s.updater_available)` directly after the About item.
  - In the `app.init` closure, before `init_mcp_if_enabled`: `initial_state.updater_available = crate::updater::start(headless_snap || has_scene).is_ok();`. Because the hash changes, the first `sync_native_menu` call re-sends the menu with the item enabled.

- [ ] **Step 4: Run** the full test suite with `cargo test --workspace --release` → all pass. Then run `cargo run -p darkrune --release -- --chrome --snap=/tmp/dr-default.png --scene default`. Expected: stderr prints `updater Err(Headless)` and the snapshot is unchanged with `0 overlapping elements`.

- [ ] **Step 5: Commit:** `git commit -m "feat(app): Check for Updates menu item backed by Sparkle"`

---

### Task 3: `dr open` resolves a symlinked executable

**Files:**
- Modify: `crates/cli/src/commands.rs:3570` (extract the helper)

**Interfaces:**
- Produces: `fn sibling_gui_path(exe: &Path) -> Option<PathBuf>`. It canonicalizes `exe` (falling back to `exe` itself on error) and returns `<dir>/darkrune` if that file exists.

- [ ] **Step 1: Write failing test** (tempdir via `std::env::temp_dir()` plus a unique subdir; Unix-only `#[cfg(unix)]`):

```rust
#[test]
fn sibling_gui_resolves_symlinked_exe() {
    // real/  { dr, darkrune }   bin/dr -> real/dr
    let (root, real, bin) = /* create dirs */;
    let link = bin.join("dr");
    std::os::unix::fs::symlink(real.join("dr"), &link).unwrap();
    assert_eq!(sibling_gui_path(&link), Some(std::fs::canonicalize(real.join("darkrune")).unwrap()));
    assert_eq!(sibling_gui_path(&bin.join("missing")), None);
}
```

- [ ] **Step 2: Run** `cargo test -p darkrune-cli --release sibling_gui_resolves_symlinked_exe` → FAIL.

- [ ] **Step 3: Implement** the helper and use it at line 3570.

- [ ] **Step 4: Run** the same test → PASS.

- [ ] **Step 5: Commit:** `git commit -m "fix(cli): dr open finds bundled GUI through symlinks"`

---

### Task 4: Fetch the pinned Sparkle framework

**Files:**
- Create: `scripts/fetch_sparkle.sh`

**Interfaces:**
- Produces: `scripts/fetch_sparkle.sh [dest]` (default `target/sparkle`). Afterwards `<dest>/Sparkle.framework` and `<dest>/bin/sign_update` exist. It prints the framework path on its last stdout line, exits non-zero on a checksum mismatch, and is idempotent (skips the download if `<dest>/.version` contains `2.10.1`).

- [ ] **Step 1: Write the script:** `curl -fsSL` to a temp file, `shasum -a 256` compared with the pinned digest, `tar -xJf` into `<dest>`, write `.version`.
- [ ] **Step 2: Verify** with `scripts/fetch_sparkle.sh && ls target/sparkle/Sparkle.framework/Versions/B/Autoupdate target/sparkle/bin/sign_update`. Expected: both paths listed. Run it a second time: it prints `already present` and does not download.
- [ ] **Step 3: Verify tamper detection:** `SPARKLE_SHA256=deadbeef scripts/fetch_sparkle.sh /tmp/sp-test`. Expected: non-zero exit with `checksum mismatch` (the script lets the env var override the pin for this test only).
- [ ] **Step 4: Check the `sign_update` key flag** (the docs don't list it): run `target/sparkle/bin/sign_update --help` and record in the script header the flag that reads the private key from a file or stdin (expected `--ed-key-file <path>`; `-` for stdin). Task 7 uses exactly that flag.
- [ ] **Step 5: Commit:** `git commit -m "build: fetch pinned Sparkle 2.10.1 with checksum verification"`

---

### Task 5: Appcast generator

**Files:**
- Create: `scripts/appcast.py`
- Create: `scripts/tests/test_appcast.py`
- Create: `packaging/sparkle/appcast.empty.xml` (an RSS 2.0 channel with the Sparkle namespace, title `Darkrune`, no items)
- Modify: `.github/workflows/ci.yml` (add a step: `python3 -m unittest discover -s scripts/tests -v`)

**Interfaces:**
- Produces (module functions plus the CLI):
  - `is_stable_tag(tag: str) -> bool`: true for `v1.2.3`, false if the tag contains `-`.
  - `parse_sign_update(output: str) -> tuple[str, int]`: parses `sparkle:edSignature="…" length="…"`; raises `ValueError` on anything else.
  - `add_item(feed_xml: str, *, version: str, url: str, signature: str, length: int, notes_markdown: str, notes_url: str, pub_date: str, max_items: int = 10) -> str`
  - CLI: `python3 scripts/appcast.py add --feed IN --out OUT --version 0.4.0 --url URL --sign-update-output "…" --notes-file NOTES.md --notes-url URL [--pub-date RFC2822]` and `python3 scripts/appcast.py is-stable TAG` (exit 0 or 1).
- Item shape: `<title>Darkrune 0.4.0</title>`, `<pubDate>`, `<sparkle:version>0.4.0</sparkle:version>`, `<sparkle:shortVersionString>0.4.0</sparkle:shortVersionString>`, `<sparkle:minimumSystemVersion>14.0</sparkle:minimumSystemVersion>`, `<sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>`, `<sparkle:fullReleaseNotesLink>URL</sparkle:fullReleaseNotesLink>`, `<description sparkle:format="markdown"><![CDATA[…]]></description>`, `<enclosure url=… sparkle:edSignature=… length=… type="application/octet-stream"/>`. Newest item first.

- [ ] **Step 1: Write failing tests:**

```python
def test_is_stable_tag(self):
    self.assertTrue(is_stable_tag("v0.4.0")); self.assertFalse(is_stable_tag("v0.5.0-rc.1"))
def test_parse_sign_update(self):
    self.assertEqual(parse_sign_update('sparkle:edSignature="abc==" length="1623481"\n'), ("abc==", 1623481))
    with self.assertRaises(ValueError): parse_sign_update("garbage")
def test_add_item_to_empty_feed(self):  # one <item>, sparkle:version 0.4.0, enclosure attrs exact, minimumSystemVersion 14.0
def test_add_item_newest_first(self):    # add 0.4.0 then 0.4.1 → items[0] version == "0.4.1"
def test_add_item_replaces_same_version(self):  # add 0.4.0 twice with different sig → 1 item, second sig
def test_add_item_caps_history(self):    # 12 adds, max_items=10 → 10 items, oldest dropped
def test_output_parses_and_keeps_namespace(self):  # ET.fromstring ok; 'xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"' in output
def test_notes_cdata_survives_special_chars(self):  # notes "a < b & **c**" round-trips intact in description text
```

- [ ] **Step 2: Run** `python3 -m unittest discover -s scripts/tests -v` → failures/import error.
- [ ] **Step 3: Implement** with `xml.etree.ElementTree`, registering the `sparkle` namespace. ElementTree drops CDATA, so write `description` text escaped as normal text; Sparkle reads either form, and the test checks the round-tripped text, not the CDATA syntax.
- [ ] **Step 4: Run** the tests → all pass.
- [ ] **Step 5: Commit:** `git commit -m "build: appcast generator with tests"`

---

### Task 6: Homebrew cask renderer

**Files:**
- Create: `scripts/cask.py`
- Create: `scripts/tests/test_cask.py`

**Interfaces:**
- Produces: `render_cask(version: str, sha256: str) -> str` and the CLI `python3 scripts/cask.py --version 0.4.0 --sha256 <hex> > darkrune.rb`.
- The exact output (this is fixed copy):

```ruby
cask "darkrune" do
  version "0.4.0"
  sha256 "<sha256>"

  url "https://github.com/sambitcreate/darkrune/releases/download/v#{version}/Darkrune-v#{version}-macos-arm64.dmg"
  name "Darkrune"
  desc "GPU-accelerated RAW photo editor"
  homepage "https://github.com/sambitcreate/darkrune"

  livecheck do
    url :url
    strategy :github_latest
  end

  auto_updates true
  depends_on arch: :arm64
  depends_on macos: ">= :sonoma"

  app "Darkrune.app"
  binary "#{appdir}/Darkrune.app/Contents/MacOS/dr"

  zap trash: [
    "~/.config/darkrune",
    "~/Library/Caches/com.sambitcreate.darkrune",
    "~/Library/HTTPStorages/com.sambitcreate.darkrune",
    "~/Library/Preferences/com.sambitcreate.darkrune.plist",
    "~/Library/Saved Application State/com.sambitcreate.darkrune.savedState",
  ]
end
```

- [ ] **Step 1: Write failing tests:** `test_render_contains_version_and_sha` (both appear once each in the right lines), `test_render_rejects_bad_sha` (`ValueError` unless the value is 64 lowercase hex characters), `test_render_rejects_prerelease_version` (`ValueError` for `0.5.0-rc.1`), `test_render_is_deterministic` (two calls are byte-equal and end with `"end\n"`).
- [ ] **Step 2: Run** `python3 -m unittest discover -s scripts/tests -v` → fail.
- [ ] **Step 3: Implement** with a string template.
- [ ] **Step 4: Run** the tests → pass. On the Mac, also run `python3 scripts/cask.py --version 0.3.0 --sha256 $(printf '0%.0s' {1..64}) > /tmp/darkrune.rb && brew style --cask /tmp/darkrune.rb`. Expected: `no offenses detected`.
- [ ] **Step 5: Commit:** `git commit -m "build: Homebrew cask renderer with tests"`

---

### Task 7: Packaging and release workflow

**Files:**
- Create: `packaging/sparkle/ed25519_public_key.txt` (one line, filled in during Task 8 step 1; the task can land with it empty)
- Modify: `scripts/package_macos.sh`
- Modify: `.github/workflows/release.yml`

**Interfaces:**
- Consumes: `scripts/fetch_sparkle.sh` (Task 4), `scripts/appcast.py` (Task 5), `scripts/cask.py` (Task 6).
- Produces, in `dist/`: `Darkrune-<tag>-macos-arm64.zip` and `sparkle-sign.txt` (raw `sign_update` output), next to the existing DMG, tarball and `SHA256SUMS.txt` (which now includes the zip).

**`package_macos.sh` changes:**
- Read `SPARKLE_DIR` (default `target/sparkle`) and the public key file. If `APPLE_SIGNING_IDENTITY` is set and either is missing or empty, fail with `error: Sparkle framework or public key missing for a signed release`. If unsigned, embed only when both are present.
- Copy `dr` into `Contents/MacOS/dr` as well as `STAGE_DIR/dr`.
- `ditto` `Sparkle.framework` into `Contents/Frameworks/` (keeps symlinks), then `rm -rf` its `Versions/B/XPCServices` and the top-level `XPCServices` symlink.
- Info.plist gets `SUFeedURL`, `SUPublicEDKey`, `SUEnableAutomaticChecks` = `true`, `SUScheduledCheckInterval` = `86400`, `SUVerifyUpdateBeforeExtraction` = `true`.
- Signing order: exactly the Global Constraints order.
- After the app is stapled: `ditto -c -k --sequesterRsrc --keepParent` to the zip. If `SPARKLE_ED_PRIVATE_KEY_PATH` is set, write `sign_update <flag from Task 4> "$SPARKLE_ED_PRIVATE_KEY_PATH" <zip> > dist/sparkle-sign.txt`.

**`release.yml` changes:**
- `concurrency: { group: release, cancel-in-progress: false }`.
- Before packaging: `scripts/fetch_sparkle.sh`. Write `secrets.SPARKLE_ED_PRIVATE_KEY` to `$RUNNER_TEMP/sparkle_ed.key` (chmod 600) and add it to the existing cleanup step.
- Publish step: add the zip to the `gh release create/upload` asset list. Add `--prerelease` when `appcast.py is-stable` exits 1.
- New step `Publish appcast` (`if: steps.stable.outputs.stable == 'true'`):
  - Fetch the current feed from the `gh-pages` branch, falling back to `packaging/sparkle/appcast.empty.xml`.
  - Run `gh release view $TAG --json body -q .body > notes.md`.
  - Run `appcast.py add` with `--url https://github.com/sambitcreate/darkrune/releases/download/$TAG/Darkrune-$TAG-macos-arm64.zip` and `--notes-url https://github.com/sambitcreate/darkrune/releases/tag/$TAG`.
  - Commit `appcast.xml` to `gh-pages` (`git worktree add` + commit + push with `GITHUB_TOKEN`). Commit message: `appcast: $TAG`.
- New step `Bump Homebrew cask` (same `if:`):
  - Read the DMG's SHA-256 from `SHA256SUMS.txt` and run `cask.py`.
  - Clone `https://x-access-token:${HOMEBREW_TAP_TOKEN}@github.com/sambitcreate/homebrew-tap`, write `Casks/darkrune.rb`, and commit `darkrune $VERSION` only if the content changed, then push.
  - If the secret is empty, skip with a `::warning::` so a missing token never fails the release.

- [ ] **Step 1: Implement the `package_macos.sh` changes.**
- [ ] **Step 2: Verify unsigned locally:** `cargo build --workspace --release && scripts/fetch_sparkle.sh && scripts/package_macos.sh v0.0.0-local /tmp/dr-dist`. Then run `plutil -lint` on the staged Info.plist (temporarily keep the stage with `KEEP_STAGE=1`, a debug toggle to add) and confirm both `Contents/MacOS/dr` and `Contents/Frameworks/Sparkle.framework/Versions/B/Autoupdate` exist and `XPCServices` is gone.
- [ ] **Step 3: Verify signed locally** (the user's Developer ID is in the login keychain; skip notarization): `APPLE_SIGNING_IDENTITY="Developer ID Application: …" scripts/package_macos.sh v0.0.0-local /tmp/dr-dist`. Then run `codesign --verify --deep --strict --verbose=2 Darkrune.app`. Expected: `valid on disk` / `satisfies its Designated Requirement`. Launch the app: stderr prints `updater Ok(())` and the "Check for Updates…" item is enabled.
- [ ] **Step 4: Implement the `release.yml` changes.** Run `actionlint .github/workflows/release.yml` (`brew install actionlint` if missing) → no errors.
- [ ] **Step 5: Commit:** `git commit -m "ci: ship Sparkle zip, publish appcast to Pages, bump Homebrew tap"`

---

### Task 8: One-time setup and docs (needs the user)

**Files:**
- Create: `docs/RELEASING.md`
- Modify: `README.md` (Install section: the `brew install --cask sambitcreate/tap/darkrune` line plus the DMG link; note that the app updates itself via Sparkle)
- Modify: `packaging/sparkle/ed25519_public_key.txt`

Each step below is an outward-facing action. The user performs it, or the agent does it only after an explicit yes in chat.

- [ ] **Step 1: Generate the EdDSA key pair (user, on their Mac):**
  - Run `target/sparkle/bin/generate_keys`. This stores the private key in the login keychain and prints the public key.
  - Run `target/sparkle/bin/generate_keys -x /tmp/sparkle_ed.key` to export it.
  - Add it as a secret: `gh secret set SPARKLE_ED_PRIVATE_KEY < /tmp/sparkle_ed.key`, then `rm -P /tmp/sparkle_ed.key`.
  - Paste the public key into `packaging/sparkle/ed25519_public_key.txt`.
  - **Losing the private key means shipped apps can never verify another update**, so back it up in 1Password.
- [ ] **Step 2: Bootstrap `gh-pages`:** create an orphan branch containing only `appcast.xml` (a copy of `appcast.empty.xml`) and `.nojekyll`, push it, then enable Pages with source `gh-pages` / root. Verify: `curl -fsS https://sambitcreate.github.io/darkrune/appcast.xml` returns the empty channel.
- [ ] **Step 3: Create the tap repo:** `gh repo create sambitcreate/homebrew-tap --public` with a README. Create a fine-grained PAT (Contents: read and write, that repo only, 1-year expiry) and run `gh secret set HOMEBREW_TAP_TOKEN`. Put the PAT expiry date in `docs/RELEASING.md`.
- [ ] **Step 4: Write `docs/RELEASING.md`:** the release flow (tag → workflow), every secret (`SPARKLE_ED_PRIVATE_KEY`, `HOMEBREW_TAP_TOKEN`, plus the existing Apple ones), the stable-vs-prerelease rule, key-loss and rotation notes (rotating requires a release signed by the old key that ships the new `SUPublicEDKey`), and how to pull a bad release (delete its appcast item on `gh-pages`).
- [ ] **Step 5: Commit:** `git commit -m "docs: release process for Sparkle + Homebrew"`

---

### Task 9: End-to-end release verification

- [ ] **Step 1:** Merge, bump the workspace version to `0.4.0`, tag `v0.4.0`. Release notes must say: "First version with automatic updates — install this one manually from the DMG or Homebrew; future versions arrive in-app."
- [ ] **Step 2: Verify the artifacts:**
  - The release has the DMG, zip, tarball and SHA256SUMS.
  - `curl -fsS https://sambitcreate.github.io/darkrune/appcast.xml` shows one 0.4.0 item whose enclosure URL returns HTTP 200 (`curl -sIL <url> | grep -i '^http'`).
  - The `homebrew-tap` repo has the `darkrune 0.4.0` commit.
- [ ] **Step 3: Install:** `brew install --cask sambitcreate/tap/darkrune` → `/Applications/Darkrune.app` launches. `dr --version` prints `0.4.0`. `dr open` launches the GUI. In the app, Check for Updates… reports "You're up to date".
- [ ] **Step 4: Cut `v0.4.1`** (any small fix). In the 0.4.0 app, Check for Updates… offers 0.4.1 with the markdown notes, then installs and relaunches. After relaunch, About shows 0.4.1 and `dr --version` prints `0.4.1`. `brew outdated --cask` does **not** list darkrune (because `auto_updates true`). `brew upgrade --cask --greedy darkrune` is a no-op.
- [ ] **Step 5: Negative check:** tag `v0.4.2-rc.1` → a GitHub prerelease is created, the appcast still tops out at 0.4.1, and the tap is unchanged.
