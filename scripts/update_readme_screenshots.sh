#!/usr/bin/env bash
# Regenerates (or verifies) all README screenshots under docs/assets/ using Darkrune's
# deterministic headless GPU renderer (`--chrome --snap`).
#
# Usage:
#   ./scripts/update_readme_screenshots.sh            # build release binary & update docs/assets/darkroom-*.png
#   ./scripts/update_readme_screenshots.sh --check    # render to temp dir and fail if any README screenshot drifted
#   ./scripts/update_readme_screenshots.sh --no-build # reuse existing target/release/darkrune
#   ./scripts/update_readme_screenshots.sh --quiet    # minimal output (used by .githooks/pre-commit)

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

CHECK_ONLY=0
NO_BUILD=0
QUIET=0
MAX_DIM=1600

for arg in "$@"; do
  case "$arg" in
    --check) CHECK_ONLY=1 ;;
    --no-build) NO_BUILD=1 ;;
    --quiet) QUIET=1 ;;
    -h|--help)
      sed -n '2,10p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $arg" >&2
      exit 2
      ;;
  esac
done

log() {
  if [[ "$QUIET" -eq 0 ]]; then
    echo "$@"
  fi
}

# Authoritative mapping: <docs/assets filename>:<darkrune --scene name>
SCENES=(
  "darkroom-default.png:ambient-studio"
  "darkroom-light.png:editorial-light"
  "darkroom-color.png:color"
  "darkroom-filmstrip.png:filmstrip"
  "darkroom-settings-dark.png:settings-appearance-dark"
  "darkroom-settings-light.png:settings-appearance-light"
)

BIN="$ROOT/target/release/darkrune"
if [[ "$NO_BUILD" -eq 0 || ! -x "$BIN" ]]; then
  log "== Building darkrune (--release) =="
  if [[ "$QUIET" -eq 1 ]]; then
    cargo build -p darkrune --release --quiet
  else
    cargo build -p darkrune --release
  fi
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/darkrune-readme-snaps.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

HAS_SIPS=0
if command -v sips >/dev/null 2>&1; then
  HAS_SIPS=1
fi

log "== Rendering ${#SCENES[@]} README screenshots =="
for entry in "${SCENES[@]}"; do
  file="${entry%%:*}"
  scene="${entry#*:}"
  out="$TMP_DIR/$file"
  snap_log="$TMP_DIR/${file}.log"

  if ! "$BIN" --chrome --snap "$out" --scene "$scene" >"$snap_log" 2>&1; then
    echo "ERROR: failed to render scene '$scene' -> $file" >&2
    cat "$snap_log" >&2
    exit 1
  fi

  if ! grep -q "0 overlapping elements" "$snap_log"; then
    echo "ERROR: traffic-light overlap check failed for scene '$scene' ($file):" >&2
    cat "$snap_log" >&2
    exit 1
  fi

  if [[ "$HAS_SIPS" -eq 1 ]]; then
    sips -Z "$MAX_DIM" "$out" >/dev/null 2>&1
  fi

  log "  rendered  $file  (scene: $scene)"
done

if [[ "$CHECK_ONLY" -eq 1 ]]; then
  # Compare each rendered screenshot against the committed asset in docs/assets/.
  # Uses sips -> BMP + pure Python stdlib so zero third-party packages are required.
  python3 - "$ROOT/docs/assets" "$TMP_DIR" "${SCENES[@]}" <<'PY'
import os
import struct
import subprocess
import sys

assets_dir = sys.argv[1]
tmp_dir = sys.argv[2]
entries = sys.argv[3:]

# Tolerance allows tiny 1-LSB GPU/sips rounding while catching real visual UI changes.
PIXEL_DELTA_THRESHOLD = 6       # per-channel (0..255) difference to count a pixel as changed
CHANGED_RATIO_LIMIT = 0.0015    # 0.15% of pixels changed flags screenshot as stale
MEAN_ABS_DIFF_LIMIT = 0.35      # mean per-channel abs diff across image

def load_rgb_bytes(png_path: str, work_dir: str, tag: str) -> tuple[int, int, bytes]:
    bmp_path = os.path.join(work_dir, f"{tag}.bmp")
    subprocess.run(
        ["sips", "-s", "format", "bmp", png_path, "--out", bmp_path],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    with open(bmp_path, "rb") as f:
        data = f.read()
    if data[:2] != b"BM":
        raise RuntimeError(f"unexpected BMP header for {png_path}")
    pixel_offset = struct.unpack_from("<I", data, 10)[0]
    width, height = struct.unpack_from("<ii", data, 18)
    bpp = struct.unpack_from("<H", data, 28)[0]
    if bpp not in (24, 32):
        raise RuntimeError(f"unsupported BMP bpp={bpp} for {png_path}")
    return abs(width), abs(height), (bpp, data[pixel_offset:])

drifted = []
missing = []

for entry in entries:
    fname, scene = entry.split(":", 1)
    committed = os.path.join(assets_dir, fname)
    rendered = os.path.join(tmp_dir, fname)

    if not os.path.isfile(committed):
        missing.append((fname, scene))
        continue

    w1, h1, (bpp1, buf1) = load_rgb_bytes(committed, tmp_dir, f"old_{fname}")
    w2, h2, (bpp2, buf2) = load_rgb_bytes(rendered, tmp_dir, f"new_{fname}")

    if (w1, h1) != (w2, h2):
        drifted.append((fname, scene, f"dimensions {w1}x{h1} -> {w2}x{h2}"))
        continue

    if bpp1 == bpp2 and buf1 == buf2:
        continue

    step1 = bpp1 // 8
    step2 = bpp2 // 8
    row1 = ((w1 * step1 + 3) // 4) * 4
    row2 = ((w2 * step2 + 3) // 4) * 4

    total_pixels = w1 * h1
    changed_pixels = 0
    total_abs = 0

    # Sample every 2nd pixel in each dimension for sub-second speed (~400k pixels -> <0.15s)
    sampled = 0
    for y in range(0, h1, 2):
        off1 = y * row1
        off2 = y * row2
        for x in range(0, w1, 2):
            i1 = off1 + x * step1
            i2 = off2 + x * step2
            dr = abs(buf1[i1] - buf2[i2])
            dg = abs(buf1[i1 + 1] - buf2[i2 + 1])
            db = abs(buf1[i1 + 2] - buf2[i2 + 2])
            total_abs += dr + dg + db
            if dr > PIXEL_DELTA_THRESHOLD or dg > PIXEL_DELTA_THRESHOLD or db > PIXEL_DELTA_THRESHOLD:
                changed_pixels += 1
            sampled += 1

    changed_ratio = changed_pixels / max(sampled, 1)
    mean_abs = total_abs / max(sampled * 3, 1)

    if changed_ratio > CHANGED_RATIO_LIMIT or mean_abs > MEAN_ABS_DIFF_LIMIT:
        drifted.append(
            (fname, scene, f"{changed_ratio * 100:.2f}% pixels changed (mean Δ={mean_abs:.2f})")
        )

if missing or drifted:
    print("README screenshots are out of date:", file=sys.stderr)
    for fname, scene in missing:
        print(f"  MISSING  docs/assets/{fname} (scene: {scene})", file=sys.stderr)
    for fname, scene, detail in drifted:
        print(f"  STALE    docs/assets/{fname} (scene: {scene}) — {detail}", file=sys.stderr)
    sys.exit(1)

sys.exit(0)
PY
  log "OK: all ${#SCENES[@]} README screenshots match the current UI."
  exit 0
fi

mkdir -p "$ROOT/docs/assets"
for entry in "${SCENES[@]}"; do
  file="${entry%%:*}"
  mv -f "$TMP_DIR/$file" "$ROOT/docs/assets/$file"
done

log "== Updated ${#SCENES[@]} README screenshots in docs/assets/ =="
ls -lh "$ROOT"/docs/assets/darkroom-*.png
