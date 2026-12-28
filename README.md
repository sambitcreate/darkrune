# Darkrune

[![Website](https://img.shields.io/badge/Website-darkrune.app-2244A2.svg)](https://darkrune.app)
[![CI](https://github.com/sambitcreate/darkrune/actions/workflows/ci.yml/badge.svg)](https://github.com/sambitcreate/darkrune/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![PRs Welcome](https://img.shields.io/badge/PRs-welcome-brightgreen.svg)](CONTRIBUTING.md)

**A Mac-first, cross-platform-ready, GPU-accelerated RAW photo editor built in Rust on [Anomaly's Rune](https://github.com/anomalyco/rune).**

Inspired by **Capture One** and **Lightroom**, Darkrune runs a single-pass scene-referred linear `Rgba16Float` WGSL develop pipeline directly on Rune's native `objc2-metal` backend (with portable `rune-gpu` for DX12/Vulkan) inside an Anomaly OpenCode-styled, Apple macOS HIG-compliant darkroom interface.

<p align="center">
  <img src="docs/assets/darkroom-default.png" alt="Darkrune — Dark Mode workspace with real-time image-emitting ambient lighting, Spectral White Balance, Vertical Icon Rail, and Filmstrip" width="100%" />
</p>
<p align="center">
  <img src="docs/assets/darkroom-light.png" alt="Darkrune — Light Mode Studio UI with theme-matched canvas mat" width="49%" />
  <img src="docs/assets/darkroom-color.png" alt="3-Way Color Balance Wheels, Normalize, and Presence" width="49%" />
</p>
<p align="center">
  <img src="docs/assets/darkroom-filmstrip.png" alt="Collapsible Session Culling Filmstrip, Styles & Presets, and Auto-Advance" width="49%" />
  <img src="docs/assets/darkroom-settings-dark.png" alt="Settings — Appearance & Style Lab (Dark Mode)" width="49%" />
</p>
<p align="center">
  <img src="docs/assets/darkroom-settings-light.png" alt="Settings — Appearance & Style Lab (Light Mode)" width="100%" />
</p>

---

## Features

- **Blazing-Fast Single-Pass Linear GPU Develop (`Rgba16Float`)**
  - Scene-referred linear light pipeline (`shaders/develop.wgsl`) running directly on macOS Metal via Rune's `Compositor` + `El::effect`.
  - White Balance (Temperature & Tint), Exposure (`2^EV`), Contrast (18% middle-gray pivot), Highlights, Shadows, Whites, Blacks, Vibrance, Saturation, Optical Vignette, Film Grain, and soft filmic highlight roll-off.
  - Gated spatial **Clarity**, **Unsharp Mask Sharpening**, and edge-aware **Noise Reduction** with zero overhead when inactive.
- **Capture One-Style Pro Color Tools**
  - Interactive **3-Way Color Balance Wheels** (Shadows / Midtones / Highlights hue-chroma wheels + luma trim sliders).
  - Interactive **Fritsch-Carlson Monotonic Tone Curves** (Luma, Red, Green, Blue) baked to a `256×1` `Rgba16Float` GPU LUT texture.
  - **8-Band Color Editor (HSL)** across Red, Orange, Yellow, Green, Aqua, Blue, Purple, and Magenta with smooth angular blending.
  - Live anti-aliased **RGB + Luminance Histogram** with shadow/highlight clip telemetry.
- **Real Camera RAW Decoding & Full-Res Export**
  - **macOS Tier 1:** Hardware-accelerated Apple **`CIRAWFilter` / `CoreImage`** + **`ImageIO`** (`< 3 ms` embedded EXIF thumbnails, ProRAW, DNG, CR2/CR3, NEF, ARW, RAF, ORF, RW2, PEF, SRW, HEIC/HEIF).
  - **Cross-Platform Tier 2:** Pure-Rust **`rawler`** linear RAW + bilinear Bayer demosaic fallback, plus JPEG, PNG, TIFF, and WebP.
  - **`rayon`-parallel Full-Res Export** to 8-bit JPEG/PNG and 16-bit PNG/TIFF with verified GPU-to-CPU color-science parity.
- **Folder Session Culling & Non-Destructive Sidecars**
  - Open any folder directly (`⌘⇧O`) with zero import ceremony, collapsible Filmstrip (`F`), star ratings (`1`–`5`), Pick (`P`) / Reject (`X`) flags, `All | Picks | ★3+` filters, background neighbor prefetching on `←`/`→`, Copy/Paste Look (`⌘⇧C`/`⌘⇧V`), and `.darkrune-edit.json` sidecar persistence (`⌘S`).
- **Dual Light/Dark Studio UI & Real-Time Image-Emitting Ambient Lighting**
  - Switch seamlessly between **System**, **Light**, and **Dark** appearance (`⌘⇧L`) with a live **Settings → Appearance & Style Lab** (`Accent`, `Corners`, `Cards`, `Sliders` — `Capsule | Paddle | Thin Ring`, `Photo Canvas Mat`, and `Vertical Icon Rail | Top Tabs`).
  - **Ambient Image Lighting (`rune-light`)**: the live graded 16-bit photograph emits real-time 2D Global Illumination and specular bevel reflections onto surrounding darkroom cards, toolbar pills, and filmstrip frames — adapting automatically as you flip, edit, or switch photos (`Off | Subtle | Balanced | Studio`).
  - Unified macOS `Titlebar` with `ChromeInsets` traffic-light clearance, native `NSMenu` menu bar & context menus, `⌘K` Command Palette, 120Hz ProMotion trackpad pinch-to-zoom / two-finger rotate / drag pan, and Before/After split compare (`\`).

---

## Install

**Homebrew** (Apple Silicon, macOS 14+):
```bash
brew install --cask sambitcreate/tap/darkrune
```
This installs `Darkrune.app` and puts the `dr` CLI on your `PATH`.

**Direct download:** grab the signed, notarized `Darkrune-vX.Y.Z-macos-arm64.dmg` from [Releases](https://github.com/sambitcreate/darkrune/releases/latest).

**Updates:** from v0.4.0 on, Darkrune updates itself via Sparkle (Darkrune → *Check for Updates…*, plus a daily background check). The bundled `dr` CLI updates with the app. Set `DARKRUNE_DISABLE_UPDATER=1` to turn the updater off.

---

## Quick Start

### Prerequisites
- **macOS** (Apple Silicon recommended; Xcode Command Line Tools installed)
- **Rust** toolchain supporting **Edition 2024** (`rustc 1.85+`; tested on `1.100`)

### Build & Run
```bash
git clone https://github.com/sambitcreate/darkrune.git
cd darkrune
cargo run -p darkrune --release
```

> The app launches with a bundled sample photograph ([`assets/samples/editorial_portrait.jpg`](assets/samples/editorial_portrait.jpg)) so you can test every color wheel, tone curve, and filmstrip control immediately. Drag & drop any RAW/JPEG/PNG/TIFF/HEIC photo onto the canvas or press `⌘O` / `⌘⇧O` to open your own photos!

### Run Tests & Headless Visual Verification
```bash
./scripts/guardrails.sh
cargo test --workspace --release
cargo clippy --workspace --all-targets --release -- -D warnings

# Render a full-window GPU snapshot headlessly (no window required)
cargo run -p darkrune --release -- --chrome --snap preview.png --scene ambient-studio

# Install tracked git pre-commit hook & keep README screenshots in sync with UI changes
./scripts/install_hooks.sh
./scripts/update_readme_screenshots.sh --check   # verify docs/assets/darkroom-*.png
./scripts/update_readme_screenshots.sh           # regenerate all 6 README screenshots
```
Key headless scenes: `editorial`, `editorial-light`, `ambient-studio`, `ambient-light-mode`, `color`, `tone-curve`, `split`, `filmstrip`, `settings-appearance-dark`, `settings-appearance-light`, `settings-shortcuts`, `layers`.

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `⌘K` | Open Darkroom Command Palette |
| `⌘⇧L` | Toggle Light / Dark Studio Appearance |
| `⌘O` / `⌘⇧O` | Open Photo / Open Folder |
| `⌘⇧E` | Export Full-Resolution Image (JPEG / PNG-16 / TIFF-16) |
| `⌘S` | Save `.darkrune-edit.json` Sidecar |
| `⌘Z` / `⌘⇧Z` | Undo / Redo |
| `⌘⇧C` / `⌘⇧V` | Copy Look / Paste Look |
| `⌘R` | Reset All Adjustments |
| `\` | Toggle Before / After Split Compare |
| `⌘0` / `⌥⌘1` / `⌥⌘2` | Zoom Fit / 150% / 200% (or cursor-anchored pinch/scroll with magnetic detents) |
| `F` / `I` | Toggle Filmstrip / Toggle Right Inspector |
| `←` / `→` | Previous / Next Photo in Session |
| `1`–`5`, `0` | Set Star Rating (0 clears) |
| `P` / `X` | Toggle Pick / Reject Flag |

---

## Architecture

```text
darkrune/
├── crates/
│   ├── core/      # UI/GPU-agnostic DevelopRecipe, Fritsch-Carlson ToneCurves, 3-Way Color Balance,
│   │              # 8-Band HSL, SessionCatalog, sidecar serialization, and CPU reference color math
│   ├── decode/    # macOS CIRAWFilter/ImageIO + portable rawler RAW decode, fast thumbnails, rayon export
│   ├── engine/    # Portable rune-gpu Compositor backend, Rgba16Float image & 256x1 curve LUT textures
│   └── app/       # Anomaly OpenCode-styled Rune UI, macOS Titlebar/NSMenu, interactive pro widgets
└── shaders/
    └── develop.wgsl  # Single-pass linear Rgba16Float WGSL develop pipeline
```

---

## Roadmap

See the full, continuously updated **[Capture One (16.9.1) vs. Darkrune Feature Parity Matrix](docs/CAPTURE_ONE_PARITY.md)** for a complete tool-by-tool breakdown of what's shipped vs. planned.

- [x] **Phase 0 & 1:** Rune `Compositor` + `El::effect` 120Hz viewport, linear `Rgba16Float` WGSL develop pipeline, native RAW decoding (`CIRAWFilter` + `rawler`), full-res export, sidecar persistence.
- [x] **Phase 2:** Capture One-style 3-Way Color Balance wheels, Fritsch-Carlson RGB/Luma Tone Curves LUT, 8-Band HSL, Clarity/Sharpening/Denoise, Folder Filmstrip culling, Anomaly OpenCode UI + Apple macOS HIG polish.
- [ ] **Phase 3:** Local Adjustment Layers & Masks (Linear/Radial gradients, sparse `256×256` CoW Brush, Apple Neural Engine Subject/Sky masking via `objc2-vision`).
- [ ] **Phase 4:** Wide-gamut **Display P3** & **XDR/EDR HDR** swapchain output, ISO 21496-1 Adaptive Gain Map export, GPU WGSL AHD/RCD demosaic, and Windows/Linux CI & packaging.

---

## Contributing

**Pull requests are warmly welcomed!** Whether you're adding a color tool, improving RAW camera support, porting to Windows/Linux, or polishing accessibility and performance, see [CONTRIBUTING.md](CONTRIBUTING.md) to get started.

## License

Licensed under the [MIT License](LICENSE). Built with [Rune](https://github.com/anomalyco/rune) (MIT, © Anomaly).
