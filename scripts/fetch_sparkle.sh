#!/usr/bin/env bash
set -euo pipefail

# Download the pinned Sparkle 2 release (framework + signing tools), verify its SHA-256,
# and unpack it into <dest> (default: target/sparkle). Idempotent.
#
# Usage: scripts/fetch_sparkle.sh [dest]
#
# Afterwards:
#   <dest>/Sparkle.framework   embedded into Darkrune.app/Contents/Frameworks
#   <dest>/bin/sign_update     EdDSA-signs update archives. Private key from a file:
#                              sign_update --ed-key-file <path> <archive>
#                              (prints: sparkle:edSignature="…" length="…")
#   <dest>/bin/generate_keys   one-time key generation (see docs/RELEASING.md)
#
# SPARKLE_SHA256 may override the pinned digest (used only to test mismatch handling).

SPARKLE_VERSION="2.10.1"
PINNED_SHA256="1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27"
EXPECTED_SHA256="${SPARKLE_SHA256:-${PINNED_SHA256}}"
URL="https://github.com/sparkle-project/Sparkle/releases/download/${SPARKLE_VERSION}/Sparkle-${SPARKLE_VERSION}.tar.xz"

DEST="${1:-target/sparkle}"

if [[ -f "${DEST}/.version" && "$(cat "${DEST}/.version")" == "${SPARKLE_VERSION}" \
      && -d "${DEST}/Sparkle.framework" && -x "${DEST}/bin/sign_update" ]]; then
  echo "Sparkle ${SPARKLE_VERSION} already present in ${DEST}" >&2
  echo "${DEST}/Sparkle.framework"
  exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
ARCHIVE="${TMP}/Sparkle-${SPARKLE_VERSION}.tar.xz"

echo "==> Downloading Sparkle ${SPARKLE_VERSION}" >&2
curl -fsSL --retry 3 -o "${ARCHIVE}" "${URL}"

ACTUAL_SHA256="$(shasum -a 256 "${ARCHIVE}" | awk '{print $1}')"
if [[ "${ACTUAL_SHA256}" != "${EXPECTED_SHA256}" ]]; then
  echo "error: Sparkle checksum mismatch (expected ${EXPECTED_SHA256}, got ${ACTUAL_SHA256})" >&2
  exit 1
fi

rm -rf "${DEST}"
mkdir -p "${DEST}"
tar -xJf "${ARCHIVE}" -C "${DEST}"
echo "${SPARKLE_VERSION}" > "${DEST}/.version"

echo "${DEST}/Sparkle.framework"
