#!/usr/bin/env bash
set -euo pipefail

# Package, sign (Developer ID + Hardened Runtime), notarize (Apple Notary API),
# staple, and checksum Rune Darkroom for macOS Apple Silicon.
#
# Usage:
#   scripts/package_macos.sh <tag> [out_dir]
#
# Optional environment variables for signing & notarization:
#   APPLE_SIGNING_IDENTITY  e.g. "Developer ID Application: Name (TEAM_ID)"
#   ASC_KEY_ID              App Store Connect API Key ID
#   ASC_ISSUER_ID           App Store Connect Issuer ID (UUID)
#   ASC_PRIVATE_KEY_PATH    Path to AuthKey_<KEY_ID>.p8 (chmod 600)

TAG="${1:?Usage: scripts/package_macos.sh <tag> [out_dir]}"
OUT_DIR="${2:-dist}"
VERSION="${TAG#v}"
BUNDLE_ID="${MACOS_BUNDLE_ID:-com.sambitcreate.rune-darkroom}"
APP_NAME="Rune Darkroom"

GUI_BIN="target/release/rune-editor"
CLI_BIN="target/release/rd"

if [[ ! -x "${GUI_BIN}" || ! -x "${CLI_BIN}" ]]; then
  echo "error: expected release binaries at ${GUI_BIN} and ${CLI_BIN}" >&2
  exit 1
fi

rm -rf "${OUT_DIR}"
mkdir -p "${OUT_DIR}"

STAGE_DIR="${OUT_DIR}/rune-darkroom-${TAG}-macos-arm64"
APP_BUNDLE="${STAGE_DIR}/${APP_NAME}.app"
DMG_STAGE="${OUT_DIR}/dmg-stage"
DMG_PATH="${OUT_DIR}/Rune-Darkroom-${TAG}-macos-arm64.dmg"
TAR_PATH="${OUT_DIR}/rune-darkroom-${TAG}-macos-arm64.tar.gz"

mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources" "${STAGE_DIR}/skills/rune-darkroom"

cp "${GUI_BIN}" "${APP_BUNDLE}/Contents/MacOS/rune-editor"
cp "${CLI_BIN}" "${STAGE_DIR}/rd"
cp README.md LICENSE "${STAGE_DIR}/"
cp skills/rune-darkroom/SKILL.md "${STAGE_DIR}/skills/rune-darkroom/SKILL.md"
chmod +x "${APP_BUNDLE}/Contents/MacOS/rune-editor" "${STAGE_DIR}/rd"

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
    <string>rune-editor</string>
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
if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
  echo "==> Code signing binaries and app bundle with Developer ID + Hardened Runtime"
  codesign --force --options runtime --timestamp \
    --sign "${APPLE_SIGNING_IDENTITY}" \
    "${STAGE_DIR}/rd"

  codesign --force --options runtime --timestamp \
    --sign "${APPLE_SIGNING_IDENTITY}" \
    "${APP_BUNDLE}/Contents/MacOS/rune-editor"

  codesign --force --options runtime --timestamp \
    --sign "${APPLE_SIGNING_IDENTITY}" \
    "${APP_BUNDLE}"

  echo "==> Verifying signatures"
  codesign --verify --strict --verbose=2 "${STAGE_DIR}/rd"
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
  APP_ZIP="${OUT_DIR}/rune-darkroom-app-notarize.zip"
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

  echo "==> Submitting standalone rd CLI zip for Apple notarization"
  RD_ZIP="${OUT_DIR}/rd-cli-notarize.zip"
  ditto -c -k "${STAGE_DIR}/rd" "${RD_ZIP}"
  xcrun notarytool submit "${RD_ZIP}" \
    --key "${ASC_PRIVATE_KEY_PATH}" \
    --key-id "${ASC_KEY_ID}" \
    --issuer "${ASC_ISSUER_ID}" \
    --wait
  rm -f "${RD_ZIP}"

  echo "==> Building signed DMG with stapled ${APP_NAME}.app and notarizing DMG"
  build_dmg
  xcrun notarytool submit "${DMG_PATH}" \
    --key "${ASC_PRIVATE_KEY_PATH}" \
    --key-id "${ASC_KEY_ID}" \
    --issuer "${ASC_ISSUER_ID}" \
    --wait
  xcrun stapler staple "${DMG_PATH}"
  xcrun stapler validate "${DMG_PATH}"

  echo "==> Verifying Gatekeeper assessment"
  spctl -a -vv -t exec "${APP_BUNDLE}" || true
else
  if [[ "${SIGNED}" -eq 1 ]]; then
    echo "warning: signed with Developer ID, but ASC_* notarization env vars not set; skipping notarization" >&2
  fi
  echo "==> Building DMG"
  build_dmg
fi

echo "==> Building tarball archive"
tar -czf "${TAR_PATH}" -C "${OUT_DIR}" "rune-darkroom-${TAG}-macos-arm64"

echo "==> Writing SHA256SUMS.txt"
(
  cd "${OUT_DIR}"
  shasum -a 256 \
    "$(basename "${DMG_PATH}")" \
    "$(basename "${TAR_PATH}")" \
    > SHA256SUMS.txt
)

rm -rf "${STAGE_DIR}"
ls -lh "${OUT_DIR}"
cat "${OUT_DIR}/SHA256SUMS.txt"
