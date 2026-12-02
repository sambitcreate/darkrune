#!/usr/bin/env bash
set -euo pipefail

# Package, sign (Developer ID + Hardened Runtime), notarize (Apple Notary API),
# staple, and checksum Darkrune for macOS Apple Silicon.
#
# Usage:
#   scripts/package_macos.sh <tag> [out_dir]
#
# Optional environment variables for signing & notarization:
#   APPLE_SIGNING_IDENTITY  e.g. "Developer ID Application: Name (TEAM_ID)"
#   ASC_KEY_ID              App Store Connect API Key ID
#   ASC_ISSUER_ID           App Store Connect Issuer ID (UUID)
#   ASC_PRIVATE_KEY_PATH    Path to AuthKey_<KEY_ID>.p8 (chmod 600)
#
# Sparkle 2 in-app updates (see docs/RELEASING.md):
#   SPARKLE_DIR                  Output of scripts/fetch_sparkle.sh (default: target/sparkle)
#   SPARKLE_ED_PRIVATE_KEY_PATH  EdDSA private key file; when set AND the build was notarized,
#                                signs the update zip into ${OUT_DIR}/sparkle-sign.txt
#
# ${OUT_DIR}/NOTARIZED is written only after the app and DMG are notarized and stapled. The
# release workflow publishes the appcast / Homebrew cask only for notarized builds.
#   KEEP_STAGE=1                 Keep the staged bundle directory (debugging)

TAG="${1:?Usage: scripts/package_macos.sh <tag> [out_dir]}"
OUT_DIR="${2:-dist}"
VERSION="${TAG#v}"
BUNDLE_ID="${MACOS_BUNDLE_ID:-com.sambitcreate.darkrune}"
APP_NAME="Darkrune"
SPARKLE_FEED_URL="https://sambitcreate.github.io/darkrune/appcast.xml"
SPARKLE_DIR="${SPARKLE_DIR:-target/sparkle}"
SPARKLE_PUBLIC_KEY_FILE="packaging/sparkle/ed25519_public_key.txt"
SPARKLE_PUBLIC_KEY="$(tr -d '[:space:]' < "${SPARKLE_PUBLIC_KEY_FILE}" 2>/dev/null || true)"

EMBED_SPARKLE=0
if [[ -d "${SPARKLE_DIR}/Sparkle.framework" && -n "${SPARKLE_PUBLIC_KEY}" ]]; then
  EMBED_SPARKLE=1
elif [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
  echo "error: Sparkle framework or public key missing for a signed release" >&2
  echo "       run scripts/fetch_sparkle.sh and fill ${SPARKLE_PUBLIC_KEY_FILE}" >&2
  exit 1
else
  echo "warning: Sparkle framework or public key missing; building without in-app updates" >&2
fi

GUI_BIN="target/release/darkrune"
CLI_BIN="target/release/dr"

if [[ ! -x "${GUI_BIN}" || ! -x "${CLI_BIN}" ]]; then
  echo "error: expected release binaries at ${GUI_BIN} and ${CLI_BIN}" >&2
  exit 1
fi

rm -rf "${OUT_DIR}"
mkdir -p "${OUT_DIR}"

STAGE_DIR="${OUT_DIR}/darkrune-${TAG}-macos-arm64"
APP_BUNDLE="${STAGE_DIR}/${APP_NAME}.app"
DMG_STAGE="${OUT_DIR}/dmg-stage"
DMG_PATH="${OUT_DIR}/Darkrune-${TAG}-macos-arm64.dmg"
TAR_PATH="${OUT_DIR}/darkrune-${TAG}-macos-arm64.tar.gz"
ZIP_PATH="${OUT_DIR}/Darkrune-${TAG}-macos-arm64.zip"

mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources" "${STAGE_DIR}/skills/darkrune"

cp "${GUI_BIN}" "${APP_BUNDLE}/Contents/MacOS/darkrune"
cp "${CLI_BIN}" "${STAGE_DIR}/dr"
cp "${CLI_BIN}" "${APP_BUNDLE}/Contents/MacOS/dr"
cp assets/icons/AppIcon.icns "${APP_BUNDLE}/Contents/Resources/AppIcon.icns"
cp README.md LICENSE "${STAGE_DIR}/"
cp skills/darkrune/SKILL.md "${STAGE_DIR}/skills/darkrune/SKILL.md"
chmod +x "${APP_BUNDLE}/Contents/MacOS/darkrune" "${APP_BUNDLE}/Contents/MacOS/dr" "${STAGE_DIR}/dr"

SPARKLE_FW="${APP_BUNDLE}/Contents/Frameworks/Sparkle.framework"
SPARKLE_PLIST=""
if [[ "${EMBED_SPARKLE}" -eq 1 ]]; then
  echo "==> Embedding Sparkle.framework (XPC services removed: app is not sandboxed)"
  mkdir -p "${APP_BUNDLE}/Contents/Frameworks"
  ditto "${SPARKLE_DIR}/Sparkle.framework" "${SPARKLE_FW}"
  rm -rf "${SPARKLE_FW}/Versions/B/XPCServices" "${SPARKLE_FW}/XPCServices"
  SPARKLE_PLIST="    <key>SUFeedURL</key>
    <string>${SPARKLE_FEED_URL}</string>
    <key>SUPublicEDKey</key>
    <string>${SPARKLE_PUBLIC_KEY}</string>
    <key>SUEnableAutomaticChecks</key>
    <true/>
    <key>SUScheduledCheckInterval</key>
    <integer>86400</integer>
    <key>SUVerifyUpdateBeforeExtraction</key>
    <true/>"
fi

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleExecutable</key>
    <string>darkrune</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>${BUNDLE_ID}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.photography</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
${SPARKLE_PLIST}
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Photographic Image</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>public.camera-raw-image</string>
                <string>public.jpeg</string>
                <string>public.png</string>
                <string>public.tiff</string>
                <string>public.heic</string>
                <string>org.webmproject.webp</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
EOF

SIGNED=0
NOTARIZED=0
if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
  echo "==> Code signing binaries and app bundle with Developer ID + Hardened Runtime"
  codesign --force --options runtime --timestamp \
    --sign "${APPLE_SIGNING_IDENTITY}" \
    "${STAGE_DIR}/dr"

  # Inside-out, never --deep (Sparkle docs): helpers, framework, executables, bundle.
  if [[ "${EMBED_SPARKLE}" -eq 1 ]]; then
    for target in \
      "${SPARKLE_FW}/Versions/B/Autoupdate" \
      "${SPARKLE_FW}/Versions/B/Updater.app" \
      "${SPARKLE_FW}"; do
      codesign --force --options runtime --timestamp \
        --sign "${APPLE_SIGNING_IDENTITY}" "${target}"
    done
  fi

  codesign --force --options runtime --timestamp \
    --sign "${APPLE_SIGNING_IDENTITY}" \
    "${APP_BUNDLE}/Contents/MacOS/dr"

  codesign --force --options runtime --timestamp \
    --sign "${APPLE_SIGNING_IDENTITY}" \
    "${APP_BUNDLE}/Contents/MacOS/darkrune"

  codesign --force --options runtime --timestamp \
    --sign "${APPLE_SIGNING_IDENTITY}" \
    "${APP_BUNDLE}"

  echo "==> Verifying signatures"
  codesign --verify --strict --verbose=2 "${STAGE_DIR}/dr"
  codesign --verify --deep --strict --verbose=2 "${APP_BUNDLE}"
  SIGNED=1
else
  echo "warning: APPLE_SIGNING_IDENTITY not set; packaging unsigned archive" >&2
fi

build_dmg() {
  rm -rf "${DMG_STAGE}" "${DMG_PATH}"
  mkdir -p "${DMG_STAGE}"
  cp -R "${APP_BUNDLE}" "${DMG_STAGE}/${APP_NAME}.app"
  ln -s /Applications "${DMG_STAGE}/Applications"
  local stage_mb dmg_size_mb
  stage_mb="$(du -sm "${DMG_STAGE}" | awk '{print $1}')"
  dmg_size_mb="$((stage_mb + 128))"
  hdiutil create \
    -volname "${APP_NAME} ${TAG}" \
    -srcfolder "${DMG_STAGE}" \
    -size "${dmg_size_mb}m" \
    -fs HFS+ \
    -ov \
    -format UDZO \
    "${DMG_PATH}"
  rm -rf "${DMG_STAGE}"
  if [[ "${SIGNED}" -eq 1 ]]; then
    codesign --force --timestamp --sign "${APPLE_SIGNING_IDENTITY}" "${DMG_PATH}"
    codesign --verify --verbose=2 "${DMG_PATH}"
  fi
}

if [[ "${SIGNED}" -eq 1 && -n "${ASC_KEY_ID:-}" && -n "${ASC_ISSUER_ID:-}" && -n "${ASC_PRIVATE_KEY_PATH:-}" ]]; then
  echo "==> Submitting ${APP_NAME}.app zip for Apple notarization"
  APP_ZIP="${OUT_DIR}/darkrune-app-notarize.zip"
  ditto -c -k --keepParent "${APP_BUNDLE}" "${APP_ZIP}"
  xcrun notarytool submit "${APP_ZIP}" \
    --key "${ASC_PRIVATE_KEY_PATH}" \
    --key-id "${ASC_KEY_ID}" \
    --issuer "${ASC_ISSUER_ID}" \
    --wait
  rm -f "${APP_ZIP}"

  echo "==> Stapling notarization ticket to ${APP_NAME}.app"
  xcrun stapler staple "${APP_BUNDLE}"
  xcrun stapler validate "${APP_BUNDLE}"

  echo "==> Submitting standalone dr CLI zip for Apple notarization"
  DR_ZIP="${OUT_DIR}/dr-cli-notarize.zip"
  ditto -c -k "${STAGE_DIR}/dr" "${DR_ZIP}"
  xcrun notarytool submit "${DR_ZIP}" \
    --key "${ASC_PRIVATE_KEY_PATH}" \
    --key-id "${ASC_KEY_ID}" \
    --issuer "${ASC_ISSUER_ID}" \
    --wait
  rm -f "${DR_ZIP}"

  echo "==> Building signed DMG with stapled ${APP_NAME}.app and notarizing DMG"
  build_dmg
  xcrun notarytool submit "${DMG_PATH}" \
    --key "${ASC_PRIVATE_KEY_PATH}" \
    --key-id "${ASC_KEY_ID}" \
    --issuer "${ASC_ISSUER_ID}" \
    --wait
  xcrun stapler staple "${DMG_PATH}"
  xcrun stapler validate "${DMG_PATH}"
  NOTARIZED=1
  touch "${OUT_DIR}/NOTARIZED"

  echo "==> Verifying Gatekeeper assessment"
  spctl -a -vv -t exec "${APP_BUNDLE}" || true
else
  if [[ "${SIGNED}" -eq 1 ]]; then
    echo "warning: signed with Developer ID, but ASC_* notarization env vars not set; skipping notarization" >&2
  fi
  echo "==> Building DMG"
  build_dmg
fi

echo "==> Building Sparkle update zip (from the final, stapled-if-notarized bundle)"
ditto -c -k --sequesterRsrc --keepParent "${APP_BUNDLE}" "${ZIP_PATH}"
if [[ -n "${SPARKLE_ED_PRIVATE_KEY_PATH:-}" ]]; then
  if [[ "${EMBED_SPARKLE}" -ne 1 ]]; then
    echo "error: SPARKLE_ED_PRIVATE_KEY_PATH set but Sparkle is not embedded" >&2
    exit 1
  fi
fi
if [[ -n "${SPARKLE_ED_PRIVATE_KEY_PATH:-}" && "${NOTARIZED}" -ne 1 ]]; then
  echo "warning: build is not notarized; not EdDSA-signing the update zip, so it will not be offered to users" >&2
elif [[ -n "${SPARKLE_ED_PRIVATE_KEY_PATH:-}" ]]; then
  echo "==> EdDSA-signing update zip"
  "${SPARKLE_DIR}/bin/sign_update" --ed-key-file "${SPARKLE_ED_PRIVATE_KEY_PATH}" "${ZIP_PATH}" \
    > "${OUT_DIR}/sparkle-sign.txt"
  cat "${OUT_DIR}/sparkle-sign.txt"
fi

echo "==> Building tarball archive"
tar -czf "${TAR_PATH}" -C "${OUT_DIR}" "darkrune-${TAG}-macos-arm64"

echo "==> Writing SHA256SUMS.txt"
(
  cd "${OUT_DIR}"
  shasum -a 256 \
    "$(basename "${DMG_PATH}")" \
    "$(basename "${TAR_PATH}")" \
    "$(basename "${ZIP_PATH}")" \
    > SHA256SUMS.txt
)

if [[ "${KEEP_STAGE:-0}" != "1" ]]; then
  rm -rf "${STAGE_DIR}"
fi
ls -lh "${OUT_DIR}"
cat "${OUT_DIR}/SHA256SUMS.txt"
