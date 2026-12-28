---
name: darkrune
description: Non-destructively inspect, analyze, color-grade, cull, preview, verify, and batch-export RAW and raster photographs using the Darkrune CLI (`dr`) and local MCP (`2025-11-25`) server. Use whenever the user asks to edit, color-grade, crop, cull, enhance, or batch-process photos or folders of images.
---

# Darkrune CLI (`dr`) & Local MCP — Agent Workflow Skill

`dr` and the embedded **MCP (`2025-11-25`)** server provide fast, non-destructive, scene-referred linear photo editing sharing the exact develop engine (including spatial detail, vignette, grain, and geometry) and `.darkrune-edit.json` sidecar format as the **Darkrune** macOS/cross-platform desktop app.

- **Non-destructive by default:** Originals are never modified; edits write atomically to `<photo>.darkrune-edit.json` with monotonic `revision` tracking, provenance `history`, and optimistic concurrency checks.
- **Agent-native output:** When stdout is piped, `dr` emits compact JSON / NDJSON automatically (pass `--json` or `--ndjson` explicitly if needed).
- **1:1 GUI ↔ CLI ↔ MCP extensibility:** Every slider, preset, and geometry control added to Darkrune is registered in `crates/core/src/registry.rs`. Always run `dr schema recipe`, `dr cli search <term>`, or `darkrune_get_schema` when checking newly added tools—never guess parameter names.

---

## 1. Self-Discovery (Zero Hallucinated Flags)

```bash
dr capabilities                  # Check OS, RAW decode tier, formats, built-in presets & camera profiles
dr schema recipe                 # Exact parameter IDs, min/max bounds, defaults, enums, builtin_camera_profiles
dr cli search skin               # Search commands, parameters, presets, and camera profiles by keyword
dr preset list                   # Built-in styles: neutral, warm_film, classic_chrome, editorial_bw, moody_dusk, alpine_crisp
dr profile list --make Apple --camera "iPhone 16 Pro"  # List 14 bundled MIT Camera Profiles + imported user profiles with EXIF matches
```

---

## 2. Golden 5-Step Single-Photo Editing Loop

1. **Inspect & Quantitatively Analyze (1 call):**
   ```bash
   dr analyze photo.ARW --include exif
   ```
   Check `tone.clip_pct`, `tone.dynamic_range_stops_p01_p99`, `color.cast_lab_neutral`, `color.skin_tones`, `focus.sharpness_score`, and `suggested_auto`.
   Need to neutralize a gray card or white shirt at `(0.52, 0.48)`? Add `--sample 0.52,0.48`.

2. **Apply Edits Non-Destructively (`--dry-run` optional):**
   ```bash
   # Apply a Camera Profile / Film Simulation + Base Characteristics curve + WB preset + targeted scalar/HSL/detail nudges:
   dr edit photo.ARW \
     --profile classic_chrome --profile-strength 0.85 \
     --film-curve film_extra_shadow \
     --wb-preset daylight \
     --set exposure+=0.25 \
     --set highlights=-0.35 \
     --set clarity_method=punch \
     --set sharpen_radius=1.4 \
     --set nr_color=0.25 \
     --set grain_type=silver_rich \
     --set grain_size=0.45 \
     --set hsl.orange.saturation=-0.12 \
     --agent antigravity
   ```
   Or pass a typed sparse JSON `RecipePatch` via stdin (`deny_unknown_fields` catches typos immediately):
   ```bash
   echo '{"camera_profile":"pro_standard","profile_strength":0.9,"film_curve":"film_high_contrast","wb_preset":"cloudy","exposure":"+0.30","highlights":-0.40,"curves":{"rgb":[[0,0],[0.25,0.22],[0.75,0.79],[1,1]]},"levels":{"red":{"in_black":0.02}},"wheels":{"master":{"hue_x":0.08,"luma":0.02}},"geometry":{"aspect_preset":"FourFive"}}' \
     | dr edit photo.ARW --patch -
   ```
   `RecipePatch` (shared by `dr edit --patch` and MCP `darkrune_edit_photo.patch`) supports:
   - **Camera Profiles, Film Simulations & External `.dcp`/`.icc`/`.cube` Import:**
     - `camera_profile`: 14 bundled MIT-licensed analytical `33³` 3D LUT profiles + user-imported `user:<slug>` profiles (`--profile <id>` on `dr edit`, top-level `camera_profile` on MCP `darkrune_edit_photo`, applied **before** `patch`/`set` on both surfaces):
       - **Calibration Bases (5):** `auto` (*Auto (Camera Matched)* — dual-illuminant `rawler` 738-camera Bradford matrix on RAW, neutral identity on raster), `pro_standard` (*Darkrune ProStandard* — OKLab hue-invariant contrast with skin & foliage gamut protection), `camera_generic` (*Camera Generic*), `apple_raw` (*Apple Native RAW*), `linear_scientific` (*Linear Scientific* — flat colorimetric linear).
       - **Curated Film Simulations (9):** `portrait_natural` (*Portrait Natural*), `landscape_crisp` (*Landscape Crisp*), `editorial_neutral` (*Editorial Neutral*), `classic_chrome` (*Classic Chrome*), `vivid_velvia` (*Vivid Velvia*), `soft_astia` (*Soft Astia*), `acros_mono` (*Acros Monochrome*), `warm_portra` (*Warm Portra 400*), `tungsten_cine` (*Tungsten Cine 800T*).
       - **User Profiles (`user:<slug>`):** Pure-Rust `.dcp` (Adobe DNG Camera Profile), `.icc`/`.icm` (matrix-shaper & `A2B0` `mft1`/`mft2`), and `.cube` (3D LUT up to `65³`) imported safely into `~/.config/darkrune/profiles` (`16 MiB` cap, symlink/traversal blocked, EXIF camera auto-matching).
     - `profile_strength`: `0.0..=1.0` blend strength (default `1.0`; CLI `--profile-strength <0..1>`, MCP `profile_strength`, applied before `patch`/`set`).
   - **Base Characteristics, Film Negative Conversion & White Balance Presets:**
     - `processing_mode`: `"photography"` (default) or `"film_negative"` (CLI `--processing-mode <mode>`, MCP `darkrune_edit_photo.processing_mode`).
     - `film_negative`: Stage 0.5 linear orange-mask neutralization (`base_r`/`base_g`/`base_b` `0.05..=2.0`, `density` `-1..1`, `contrast` `-1..1`, `black_clip` `0..0.45`, `white_clip` `0.55..1.0`). Sample an unexposed film border with CLI `--pick-film-base <x,y>` or MCP `film_base_pick: [x, y]` (applied before `patch`/`set` to match CLI↔MCP precedence).
     - `film_curve`: `"film_standard"` (default), `"film_extra_shadow"`, `"film_high_contrast"`, `"linear_response"` (also CLI `--film-curve <curve>` and MCP `darkrune_edit_photo.film_curve`).
     - `wb_preset`: `"as_shot"` (default), `"daylight"`, `"cloudy"`, `"shade"`, `"tungsten"`, `"fluorescent"`, `"flash"`, `"custom"` (also CLI `--wb-preset <preset>` and MCP `darkrune_edit_photo.wb_preset`; `dr inspect` and `darkrune_inspect_photo` report the live `wb_kelvin` readout from `2000 K`–`14000 K`).
   - **Scalars:** bare number (`-0.40`), signed relative string (`"+0.30"`, `"-0.10"`, `"*1.2"`), or explicit object (`{"set": 0.35}`, `{"add": 0.25}`, `{"scale": 1.2}`).
     - Includes Phase 1 detail & grain controls: `clarity_method` (`"natural"`, `"punch"`, `"neutral"`, `"classic"`), `sharpen_radius` (`0.5..=4.0`, default `1.0`), `sharpen_threshold` (`0.0..=1.0`, default `0.0`), `sharpen_halo` (`0.0..=1.0`, default `0.0`), `nr_color` (`0.0..=1.0`, default `0.0`), `grain_type` (`"fine"`, `"silver_rich"`, `"soft"`, `"cubic"`, `"tabular"`, `"harsh"`), and `grain_size` (`0.0..=1.0`, default `0.35`).
   - **Color Balance (`wheels` or top-level `*_wheel` — 3-Way + Master):**
     - Grouped: `"wheels": { "shadows": { "hue_x": -0.10, "luma": -0.02 }, "midtones": { "hue_y": 0.04 }, "highlights": { "hue_x": 0.12 }, "master": { "hue_x": 0.06, "luma": 0.02 } }` (aliases `shadows_wheel`/`midtones_wheel`/`highlights_wheel`/`master_wheel` also accepted inside `wheels` and via dot-path `--set wheels.master_wheel.hue_x=0.06`).
     - Top-level: `"shadows_wheel": { ... }`, `"midtones_wheel": { ... }`, `"highlights_wheel": { ... }`, `"master_wheel": { ... }`.
   - **Per-Channel Levels (`levels` — Master RGB + `red`/`green`/`blue`):**
     - Master RGB: `levels.{in_black,in_mid,in_white,out_black,out_white}`.
     - Per-channel: `levels.{red,green,blue}.{in_black,in_mid,in_white,out_black,out_white}` (e.g. `"levels": { "red": { "in_black": 0.02 }, "blue": { "out_white": 0.96 } }`).
   - **Tone Curves (`curves.{rgb,luma,red,green,blue}` — all 4 control-point formats plus `"reset"`/`"identity"`):**
     1. **Pair array:** `[[0, 0], [0.25, 0.20], [0.75, 0.80], [1, 1]]`
     2. **Flat array** (even count `>= 4`): `[0, 0, 0.25, 0.20, 0.75, 0.80, 1, 1]`
     3. **Keyed map:** `{"0": 0, "0.25": 0.20, "0.75": 0.80, "1": 1}`
     4. **Semicolon/comma string:** `"0,0;0.25,0.20;0.75,0.80;1,1"` (or `"reset"`)
   - **Black & White + Split Tones (`bw`):**
     - `bw.enabled`, 6-channel color sensitivity `bw.{red,yellow,green,cyan,blue,magenta}` (`-1..1`), and split toning `bw.split_shadow_hue` (`0..360`), `bw.split_shadow_sat` (`0..1`), `bw.split_highlight_hue` (`0..360`), `bw.split_highlight_sat` (`0..1`).
   - **Advanced Color Editor (4 custom slices `advanced_color.{0..3}`):**
     - Each slice supports `enabled`, `target_hue` (`0..360`), `target_sat` (`0..1`), `hue_range` (`5..180`), `sat_range` (`0.05..1`), `smoothness` (`0..1`), `hue_shift` (`-1..1`), `saturation` (`-1..1`), `lightness` (`-1..1`), and `uniformity` (`0..1`).
     - Eyedropper pickers: CLI `--pick-color-slice <idx:x,y>` (repeatable, e.g. `--pick-color-slice 0:0.25,0.20`), MCP `color_slice_pick: {"index": 0, "x": 0.25, "y": 0.20}` (applied before `patch`/`set`).
   - **Skin Tone Uniformity (`skin_tone`):**
     - `skin_tone.enabled`, `target_hue` (`0..360`), `target_sat` (`0..1`), `target_lightness` (`0..1`), `smoothness` (`0..1`), `uniformity_hue`/`uniformity_sat`/`uniformity_lightness` (`0..1`), and `amount_hue`/`amount_sat`/`amount_lightness` (`-1..1`).
     - Eyedropper picker: CLI `--pick-skin <x,y>` (e.g. `--pick-skin 0.52,0.40`), MCP `skin_pick: [0.52, 0.40]` (samples linear pixel and enables `skin_tone` before `patch`/`set`).
   - **Crop-Aware Vignetting (`vignette_method`), Optical Lens Correction (`lens`), & Keystone Perspective (`geometry.keystone_*`):**
     - `vignette_method`: `"elliptic_on_crop"` (default), `"circular_on_crop"`, `"circular"` (also CLI `--vignette-method <slug>` and MCP `vignette_method`).
     - `lens`: `lens.distortion` (`-1..1`), `lens.chromatic_aberration` (`-1..1`), `lens.purple_fringing` (`0..1`), `lens.light_falloff` (`0..1`).
     - `geometry` keystone: `geometry.keystone_vertical` (`-1..1`), `geometry.keystone_horizontal` (`-1..1`), `geometry.keystone_aspect` (`-0.5..1.0`), `geometry.keystone_amount` (`0..1`, default `0.8`).

3. **Render a Visual Proof & Inspect With Vision:**
   ```bash
   dr preview photo.ARW -o /tmp/check.jpg --max-edge 1280 --quality 85
   ```
   Open `/tmp/check.jpg` with your image-reading tool to verify skin tones, highlight roll-off, composition, and mood.

4. **Verify Perceptual Delta & Guardrails (`CIEDE2000`):**
   ```bash
   dr diff photo.ARW --assert max_highlight_clip_pct=0.5,max_skin_de2000=8.0
   ```
   Exits `0` if all guardrails pass, `1` if any limit is violated.

5. **Export Full-Resolution, Watermarked, Display P3, or Multi-Recipe Deliverables (or Hand Off to GUI):**
   ```bash
   # Single watermarked Display P3 JPEG with dynamic naming tokens:
   dr export photo.ARW -o ./deliverables --to jpeg --quality 92 \
     --naming-template '{ImageName}_{Recipe}_{ISO}' \
     --watermark '© Studio' --watermark-opacity 0.45 --watermark-position bottom_right \
     --color-space display-p3 --strip-metadata --output-sharpen 0.25

   # Simultaneous Multi-Recipe export (Full-Res JPEG + Web 2048px + Archival 16-bit TIFF):
   dr export ./shoot --picks -o ./deliverables --recipes full_res_jpeg,web_2048px,archival_16_bit_tiff

   # Or hand off to the human in Darkrune GUI:
   dr open photo.ARW
   ```

---

## 3. Batch, Virtual Variants, User Styles & Selective Clipboard Workflows

### A. Fast Folder Scan, 4-Folder Sessions, Hot Folder Auto-Ingest, 7 Color Tags & Culling
```bash
# Initialize a Capture One 4-folder session (Capture/, Selects/, Output/, Trash/):
dr session init ./client-shoot

# Watch a Hot Folder for newly arriving frames & auto-apply a Style (`--once` for deterministic scripts):
dr session watch ./client-shoot/Capture --style warm_film --once
dr session watch ./client-shoot/Capture --style "Editorial Warm" --interval-ms 500

# Convert a camera-scanned film negative by sampling its unexposed orange border:
dr edit ./scans/frame01.DNG --pick-film-base 0.04,0.04 --set film_negative.density=0.15 --set film_negative.contrast=0.20

# Scan & filter folder metadata by Pick, Rating, Color Tag, and text search:
dr session scan ./shoot --recursive --color-tag purple --search sony

# Stream perceptual + sharpness metrics for every photo (NDJSON):
dr analyze ./shoot --ndjson > /tmp/shoot.ndjson

# Reject soft frames via stdin pipe:
jq -r 'select(.analysis.focus.sharpness_score < 20) | .path' /tmp/shoot.ndjson \
  | dr cull --from-stdin --reject

# Rate, pick, and assign Capture One Color Tags (none|red|orange|yellow|green|blue|purple|pink):
dr cull ./shoot/DSC0012.ARW ./shoot/DSC0015.ARW --pick --rate 5 --color-tag green
```

### B. Camera Profiles & Film Simulations (`dr profile`), Virtual Variants, User Styles & Selective Clipboard
```bash
# List all 14 bundled MIT profiles + imported user profiles (with optional EXIF camera match highlight):
dr profile list
dr profile list --make Sony --camera "ILCE-7RM5" --json

# Import external `.dcp`, `.icc`, `.icm`, or `.cube` profiles into `~/.config/darkrune/profiles`:
dr profile import ./SonyA7RV_Natural.dcp --name sony_a7rv_natural
dr profile import ./Kodak2383.cube --name kodak_2383 --overwrite
dr edit photo.ARW --profile user:kodak_2383 --profile-strength 0.75
dr profile delete kodak_2383

# Non-destructive Virtual Variants inside `.darkrune-edit.json`:
dr variant list photo.ARW
dr variant clone photo.ARW --label "B&W Print"
dr variant new photo.ARW --label "Clean Base"
dr variant select photo.ARW --index 1
dr variant delete photo.ARW --index 2

# Save, stack-apply, and manage reusable User Styles (~/.config/darkrune/styles):
dr style save photo.ARW --name "Editorial Warm" --autoselect-adjusted
dr style list
dr style apply "Editorial Warm" ./shoot/DSC0015.ARW --stack --strength 0.65
dr style delete "Editorial Warm"

# Selective Adjustments Clipboard (`--groups` or Capture One `--autoselect-adjusted`):
dr copy-look ./shoot/DSC0012.ARW ./shoot/DSC0015.ARW --groups wb,tone,color,curves
dr copy-look ./shoot/DSC0012.ARW ./shoot --autoselect-adjusted
```

### C. Selective Copy/Paste Across a Burst (via `dr edit`)
```bash
dr edit ./shoot --picks --copy-from ./shoot/DSC0012.ARW --only wb,tone,color,hsl,curves
```

### D. Adjustment Layers, Combine Masks, AI Subject/Background, AI Select, Model Setup & Heal/Clone (`dr layer`, `dr model`, `dr heal`)
```bash
# Manage AI segmentation engines (Apple Vision ANE built-in + on-demand SAM 2.1 / SAM 3 ONNX):
dr model list                                                     # Built-in Apple Vision ANE + SAM 2.1 / SAM 3 install & license state
dr model status                                                   # Active engine, effective Subject & Interactive engines, models dir & disk usage
dr model setup sam2.1                                             # Download SAM 2.1 Hiera Tiny FP16 (~78 MB, Apache-2.0)
dr model setup sam3-tracker-q4f16 --accept-license                # Download SAM 3 Tracker Q4F16 (~302 MB, Meta SAM License)
dr model setup sam2.1 --from-dir /path/to/local/onnx              # Offline local directory import (also honors DARKRUNE_MODELS_DIR)
dr model use sam3                                                 # Persist active engine (auto|apple-vision|sam2.1|sam3|heuristic)
dr model remove sam2.1                                            # Remove installed ONNX weights

# Add a sky-burn linear gradient layer, subtract a radial subject halo, and intersect bright highlights:
dr layer add photo.ARW --name "Sky Burn" --kind linear --opacity 0.85 --set exposure=-0.6 --set dehaze=0.25
dr layer mask-add photo.ARW --index 0 --kind radial --op subtract --center 0.5,0.5 --radius 0.25,0.20 --feather 0.45
dr layer mask-add photo.ARW --index 0 --kind luma --op intersect --low 0.45 --high 1.0 --low-falloff 0.12

# One-click AI Subject, AI Background, and interactive AI Select (points/box) layers (`512×512` mask atlas):
dr layer add photo.ARW --name "Subject Pop" --kind ai-subject --engine auto --set exposure=0.35 --set clarity=0.20
dr layer add photo.ARW --name "Bg Dim" --kind ai-background --opacity 0.75 --set exposure=-0.40
dr layer add photo.ARW --name "Jacket" --kind ai-select --point 0.50,0.45,+ --point 0.15,0.20,- --box 0.25,0.20,0.75,0.85 --engine auto --set exposure=0.25
dr layer mask-add photo.ARW --index 0 --kind ai-select --op subtract --point 0.50,0.30,+ --invert --engine auto

# Inspect, update, clear masks, or remove layers:
dr layer list photo.ARW
dr layer update photo.ARW --index 0 --opacity 0.9 --set exposure+=0.1
dr layer mask-clear photo.ARW --index 0
dr layer remove photo.ARW --index 2

# Non-destructive Spot Heal (auto-selected source patch) & Clone stamps:
dr heal add photo.ARW --target 0.42,0.38 --radius 0.03 --mode heal
dr heal add photo.ARW --target 0.70,0.60 --source 0.60,0.60 --radius 0.04 --mode clone
dr heal list photo.ARW
dr heal remove photo.ARW --index 0
dr heal clear photo.ARW
```

### E. Declarative Batch Manifest (`dr batch run`)
Use a JSON manifest for conditional ISO/clipping rules and multi-target exports (always test with `--dry-run` first):
```json
{
  "schema_version": 2,
  "agent": "antigravity",
  "inputs": { "paths": ["./shoot"], "picks_only": true, "min_rating": 3 },
  "pipeline": [
    { "name": "Base Look", "ops": [{ "op": "apply_preset", "id": "warm_film", "mix": 0.75 }] },
    { "name": "High-ISO Denoise", "when": { "iso_gte": 1600 }, "ops": [{ "op": "patch", "noise_reduction": 0.32, "sharpen": 0.18 }] },
    { "name": "Highlight Guard", "when": { "highlight_clip_pct_gt": 1.0 }, "ops": [{ "op": "patch", "highlights": "-0.25" }] }
  ],
  "sidecar_mode": "update",
  "exports": [
    { "id": "archive", "output_dir": "./out/archive", "format": "tiff16" },
    { "id": "web", "output_dir": "./out/web", "filename_template": "{stem}_web.{ext}", "format": "jpeg", "quality": 90, "max_edge": 2048, "output_sharpen": 0.25 }
  ]
}
```
Run with:
```bash
dr batch run job.json --dry-run
dr batch run job.json --jobs 2 --ndjson
```

---

## 4. Photographic Color-Grading Heuristics

- **Highlight Clipping (`clip_pct.highlight_any > 1.0%`):** Pull `exposure` (`-0.2..-0.5`) and `highlights` (`-0.3..-0.6`); lift midtones with `brightness` (`+0.1..+0.2`) instead of pushing `whites`.
- **High-ISO Frames (`exif.iso >= 1600`):** Set `noise_reduction` (`0.20..0.45`) and `nr_color` (`0.25..0.55`) to suppress chroma speckle, keep `sharpen <= 0.25` with `sharpen_threshold >= 0.15` and `sharpen_halo >= 0.20`, and avoid pushing `shadows > 0.35`.
- **Portraits & Skin Tones:** Prefer `film_curve: "film_extra_shadow"` for gentle shadow roll-off, `vibrance`, targeted `hsl.orange.*`, or Capture One-style **Skin Tone Uniformity** (`--pick-skin <x,y>` + `skin_tone.uniformity_hue=0.45`, `skin_tone.uniformity_sat=0.25`) to even out blotchy redness without plastic blur. Keep `clarity <= 0.15` with `clarity_method: "natural"`. If `skin_tones.note == "magenta_cast"`, nudge `tint` slightly negative (`-0.05`) or `hsl.orange.hue` positive (`+0.06`).
- **Architecture & Wide-Angle Optics:** Straighten converging verticals with `geometry.keystone_vertical` (`+0.15..+0.45`, default `keystone_amount=0.80`), correct barrel distortion (`lens.distortion`), clean high-contrast purple edges (`lens.purple_fringing=0.35..0.65`), and lift lens corner shading (`lens.light_falloff`). Pair creative vignettes with `vignette_method: "circular_on_crop"` or `"elliptic_on_crop"` so corner darkening follows the crop frame.
- **Editorial Contrast & B&W Split Toning:** Pair `film_curve: "film_high_contrast"` or gentle negative `blacks` (`-0.08..-0.18`) with positive `contrast` (`+0.12..+0.25`) and subtle 3-way/master wheel toning (`shadows_wheel.hue_x=-0.10`, `highlights_wheel.hue_x=+0.12`). For selenium/warm-paper monochrome, set `bw.enabled=true`, `bw.split_shadow_hue=220`, `bw.split_shadow_sat=0.18`, `bw.split_highlight_hue=42`, `bw.split_highlight_sat=0.14`, and `grain_type=silver_rich`.

---

## 5. Local MCP Server (`2025-11-25`) — Live GUI & Stdio Integration

Darkrune ships a localhost-only (`127.0.0.1`) **MCP `2025-11-25`** server with 10 annotated tools:

- **Live GUI Streamable HTTP (`http://127.0.0.1:37420/mcp`):** Enable **Settings (`⌘,`) → Agent & Local MCP → Local MCP Server** inside Darkrune. Omit `path` on any tool to inspect, preview, diff, or edit the photo currently open in the 120Hz Metal viewport (preserving existing `.darkrune-edit.json` `revision` + `history` and supporting `⌘Z` undo).
- **Stdio CLI (`dr mcp`):** Runs headlessly over stdin/stdout (or `dr mcp --http --port 37420` for standalone localhost HTTP).

### MCP Tool Highlights & Safety Contracts

| Tool | Key Parameters & Capabilities |
| :--- | :--- |
| `darkrune_get_schema` | Returns registered parameter bounds, tool groups, built-in presets, and the active GUI session snapshot. |
| `darkrune_inspect_photo` | Fast read-only EXIF, **`camera_profile`**, **`profile_strength`**, Kelvin WB readout (`wb_kelvin`, `wb_preset`), `film_curve`, **`processing_mode`** (+ `film_negative` when active), rating, cull flag, **`color_tag`**, virtual variant summary, **`layer_count`**, **`layers`**, **`heal_spot_count`**, and non-default recipe overrides (`path` optional). |
| `darkrune_analyze_photo` | Quantitative tone, clipping, Zone 0–X, Lab cast, skin tones, palette, sharpness, and auto suggestions (`path`, `proxy_edge`, `fast`). |
| `darkrune_edit_photo` | Non-destructive edit with `preset` + `mix`, `auto` (`["wb","tone","levels","all"]`), **`camera_profile`** (`auto`, `pro_standard`, `classic_chrome`, `user:<slug>`, etc.), **`profile_strength`** (`0.0..=1.0`, applied before `patch`/`set`), **`processing_mode`** (`photography`/`film_negative`), **`film_base_pick`** (`[x, y]`), **`wb_pick`** (`[x, y]`), **`wb_preset`**, **`film_curve`**, **`vignette_method`**, **`skin_pick`** (`[x, y]`), **`color_slice_pick`** (`{index, x, y}`), typed sparse **`patch`** (supports `camera_profile`, `profile_strength`, `processing_mode`, `film_negative.*`, `curves.rgb`, per-channel `levels.{red,green,blue}`, `wheels.master`, `bw.split_*`, `clarity_method`, `sharpen_radius`/`threshold`/`halo`, `nr_color`, `grain_type`, `grain_size`, `advanced_color`, `skin_tone`, `lens`, `geometry.keystone_*`), dot-path `set`, `reset`, `agent`, and `dry_run`. |
| `darkrune_preview_photo` | Full-parity render (camera profile 3D LUT, spatial detail, vignette, grain, geometry, layers, heal/clone, film negative, Catmull-Rom) returning inline base64 JPEG `ImageContent` + clipping telemetry. Optional `out` writes to disk safely (raster extensions only; rejects RAW/source paths; `overwrite: false` by default — pass `"overwrite": true` to replace an existing file). |
| `darkrune_diff_photo` | Computes CIEDE2000 color delta, EV shift, clipping deltas, and field diffs (`against_preset` optional). Supports **`assertions`** (`max_highlight_clip_pct`, `max_shadow_clip_pct`, `max_skin_de2000`, `max_mean_de2000`) to enforce quantitative guardrails. |
| `darkrune_cull_or_export` | `action: "cull"` (`rating` `0..5`, `flag`: `pick`/`reject`/`none`, **`color_tag`**: `none`/`red`/`orange`/`yellow`/`green`/`blue`/`purple`/`pink`) or `action: "export"` (`out`, `format`, `quality`, `max_edge`, **`naming_template`**, **`watermark`** `{text, opacity, scale, position}`, **`strip_metadata`**, **`color_space`** `srgb`/`display_p3`, **`recipes`** multi-recipe array, **`overwrite`** defaulting to `false`). Rejects RAW extensions, non-image extensions, traversal subfolders, and source-file paths. `action: "cull"` accepts only `path`/`rating`/`flag`/`color_tag`; export options there fail with `VALIDATION_ERROR`. |
| `darkrune_manage_workflow` | Capture One workflow operations (`action`): **`profile_list`** (optional EXIF `camera_make`/`camera_model` for camera-match sorting; pinned strictly to `~/.config/darkrune/profiles` — untrusted `profiles_dir` is rejected), **`variant_list`**, **`variant_new`**, **`variant_clone`**, **`variant_select`**, **`variant_delete`**, **`style_list`**, **`style_save`** (`autoselect_adjusted`, traversal-safe slug), **`style_apply`** (`stack`, `strength`), **`style_delete`**, **`copy_selective_groups`** (`src_path`, `dst_path`, `groups`, `autoselect_adjusted`), and **`session_init`** (`dir`, traversal/symlink-safe 4-folder Capture One session creation). |
| `darkrune_edit_layers` | Non-destructive Adjustment Layers (up to 16), Composable Masks (`add`/`subtract`/`intersect` for `filled`/`linear`/`radial`/`luma`/`brush`/`ai_subject`/`ai_background`/`ai_select`), Local Adjustments, and Spot Heal/Clone (up to 16) via `action`: **`layer_list`**, **`layer_add`**, **`layer_update`**, **`layer_remove`**, **`mask_add`**, **`mask_clear`**, **`ai_subject`** (optional `engine`), **`ai_background`** (optional `engine`), **`ai_select`** (`points: [{x, y, positive}]`, `box: [x0, y0, x1, y1]`, `invert`, `engine`, optional `layer_index`/`index`/`id`, `name`, `op`), **`heal_list`**, **`heal_add`**, **`heal_remove`**, **`heal_clear`** (live GUI `⌘Z` undo sync + segmentation telemetry: `engine_used`, `backend_label`, `elapsed_ms`, `instance_count`, `iou_score`, `fallback_note`). |
| `darkrune_models` | Manage AI segmentation engines and on-demand ONNX models (built-in Apple Vision ANE + SAM 2.1 Hiera Tiny + SAM 3 Tracker Q4F16/FP16) via `action`: **`list`**, **`status`**, **`use`** (`engine`: `auto`/`apple_vision`/`sam2.1`/`sam3`/`heuristic`), **`download`** (`model`, `accept_license`), **`setup_local`** (`model`, `source_dir`, `accept_license`; rejects traversal/symlink paths), and **`remove`** (`model`). Enforces explicit `accept_license: true` for Meta SAM License (SAM 3) models. |

### Example MCP Tool Calls

```json
// 1. List available Camera Profiles with EXIF auto-match via darkrune_manage_workflow:
{
  "action": "profile_list",
  "camera_make": "Fujifilm",
  "camera_model": "X-T5"
}

// 2. Live-GUI edit with camera_profile, profile_strength, film_curve, wb_preset, skin_pick, color_slice_pick, lens, and keystone:
{
  "camera_profile": "classic_chrome",
  "profile_strength": 0.85,
  "film_curve": "film_extra_shadow",
  "wb_preset": "daylight",
  "vignette_method": "circular_on_crop",
  "skin_pick": [0.52, 0.40],
  "color_slice_pick": { "index": 0, "x": 0.20, "y": 0.15 },
  "patch": {
    "exposure": "+0.25",
    "highlights": -0.35,
    "vignette": -0.20,
    "clarity": 0.18,
    "clarity_method": "natural",
    "sharpen": 0.30,
    "sharpen_radius": 1.4,
    "sharpen_threshold": 0.10,
    "sharpen_halo": 0.25,
    "nr_color": 0.20,
    "grain": 0.15,
    "grain_type": "silver_rich",
    "grain_size": 0.45,
    "skin_tone": { "uniformity_hue": 0.45, "uniformity_sat": 0.25 },
    "advanced_color": { "0": { "uniformity": 0.35, "saturation": 0.18 } },
    "lens": { "distortion": -0.12, "chromatic_aberration": 0.20, "purple_fringing": 0.35 },
    "levels": { "red": { "in_black": 0.02 } },
    "wheels": {
      "master": { "hue_x": 0.04, "luma": 0.01 },
      "shadows": { "hue_x": -0.10, "luma": -0.02 },
      "highlights": { "hue_x": 0.12 }
    },
    "curves": {
      "rgb": [[0, 0], [0.25, 0.22], [0.75, 0.79], [1, 1]],
      "luma": [[0, 0], [0.25, 0.20], [0.75, 0.80], [1, 1]]
    },
    "geometry": { "aspect_preset": "FourFive", "keystone_vertical": 0.18 }
  }
}

// 2. Verify perceptual guardrails in darkrune_diff_photo:
{
  "against_preset": "neutral",
  "assertions": {
    "max_highlight_clip_pct": 0.5,
    "max_shadow_clip_pct": 1.0,
    "max_skin_de2000": 8.0,
    "max_mean_de2000": 15.0
  }
}

// 3. Safe disk preview / export (explicit overwrite required if file already exists):
{
  "out": "/tmp/proof.jpg",
  "max_edge": 1280,
  "quality": 85,
  "overwrite": false
}

// 4. Interactive AI Select layer via darkrune_edit_layers:
{
  "action": "ai_select",
  "name": "Subject Jacket",
  "engine": "auto",
  "points": [{ "x": 0.50, "y": 0.42, "positive": true }, { "x": 0.15, "y": 0.20, "positive": false }],
  "box": [0.25, 0.18, 0.75, 0.85],
  "invert": false,
  "adjustments": { "exposure": 0.30, "clarity": 0.15 }
}

// 5. Inspect or configure AI segmentation models via darkrune_models:
{ "action": "status" }
{ "action": "setup_local", "model": "sam3-tracker-q4f16", "source_dir": "/path/to/sam3-onnx", "accept_license": true }
{ "action": "use", "engine": "sam3" }
```

## Develop Tools (2026-11 parity wave)

New Capture One 16.9 develop-pipeline parameters. Every one is registered in the param registry
(`dr schema`, `dr cli search`), editable via `dr edit --set <id>=<v>` / `--patch`, `dr batch`, the
GUI inspector, and MCP `darkrune_edit_photo` (`patch` or `set`), and is rendered identically by the GPU
viewport and CPU export (`< 2e-3` sRGB parity). All default to a zero-cost bypass.

### Noise Reduction — `Details` & `Single Pixel` (Detail tab → Noise Reduction)

| id | range | default | effect |
| :--- | :--- | :--- | :--- |
| `nr_details` | `0..1` | `0` | Preserves fine luminance texture during Luminance NR (tightens the bilateral range kernel, eases the luma blend). Only acts when `noise_reduction > 0`; chroma NR is unaffected. |
| `nr_single_pixel` | `0..1` | `0` | Hot/dead/impulse pixel suppression: an isolated pixel outside its 8 neighbours' per-channel envelope is replaced by their median; higher = more sensitive. Edges and textures are untouched. |

```bash
dr edit IMG_0042.CR3 --set noise_reduction=0.35 --set nr_details=0.6 --set nr_single_pixel=0.4
# aliases: single_pixel / hot_pixel -> nr_single_pixel, nr_detail -> nr_details
```

MCP: `{"patch": {"noise_reduction": 0.35, "nr_details": 0.6, "nr_single_pixel": 0.4}}`.

### Moiré — `Amount` & `Pattern` (Detail tab → Noise Reduction)

| id | range | default | effect |
| :--- | :--- | :--- | :--- |
| `moire_amount` | `0..1` | `0` | Chroma-only bilateral low-pass on high-frequency false colour (fabric/architecture aliasing). Luminance is preserved (luma-normalised chroma blend); only pixels whose chroma deviates from their ring neighbours are touched. |
| `moire_pattern` | `0..1` | `0.5` | Pattern size: low-pass ring radius `2px` (fine, `0`) .. `8px` (coarse, `1`). |

```bash
dr edit IMG_0042.CR3 --set moire_amount=0.7 --set moire_pattern=0.3   # alias: moire -> moire_amount
```

### Lens — `Sharpness Falloff`, `Diffraction Correction`, `Hide Distorted Areas` (Lens tab → Lens Correction)

| id | range | default | effect |
| :--- | :--- | :--- | :--- |
| `lens.sharpness_falloff` | `0..1` | `0` | Radial corner sharpening that compensates optical softness: zero at the optical centre, ramping to full strength in the corners (oriented-frame radius, like `light_falloff`). |
| `lens.diffraction` | `0..1` | `0` | Global two-scale (1px / 2px) deconvolution-style sharpening for small-aperture diffraction softness. |
| `lens.hide_distorted` | `bool` | `false` | Auto-zooms about the optical centre so pincushion-side `lens.distortion > 0` never reveals empty borders. The minimal scale is solved from the distortion model (corner constraint); no effect for `distortion <= 0`. |

```bash
dr edit IMG_0042.CR3 --set lens.distortion=0.6 --set lens.hide_distorted=true \
  --set lens.sharpness_falloff=0.5 --set lens.diffraction=0.3
# aliases: sharpness_falloff, diffraction / diffraction_correction, hide_distorted / hide_distorted_areas
```

MCP: `{"patch": {"lens": {"distortion": 0.6, "hide_distorted": true, "sharpness_falloff": 0.5, "diffraction": 0.3}}}`.

### Keystone — `Skew` (Lens tab → Keystone)

| id | range | default | effect |
| :--- | :--- | :--- | :--- |
| `geometry.keystone_skew` | `-1..1` | `0` | Affine shear term inside the 3×3 keystone homography (scaled by `keystone_amount`) correcting a sheared / rotated subject plane. Auto-scales so no empty corners appear. Geometry-only; GPU viewport, CPU export and GUI picking agree. |

```bash
dr edit IMG_0042.CR3 --set geometry.keystone_vertical=0.3 --set geometry.keystone_skew=-0.2   # alias: skew
```

MCP: `{"patch": {"geometry": {"keystone_vertical": 0.3, "keystone_skew": -0.2}}}`.

### Crop — Custom Ratios & `Switch Orientation` (Lens tab → Crop & Aspect)

| id | value | effect |
| :--- | :--- | :--- |
| `geometry.custom_ratio` | `W:H` string (CLI/`set`) or `[w, h]` (patch) | Sets `aspect_preset = custom` and snaps the crop (centred) to the ratio. `w/h` must be in `0.05..=20`. `geometry.aspect_preset` also accepts a bare `W:H`. |
| `geometry.switch_orientation` | action `true` | Capture One `Shift+X`: swaps the crop landscape ↔ portrait around its centre; fixed ratios become the inverse custom ratio (`3:2` → `2:3`), `free` swaps pixel extents, `1:1` unchanged. Needs source dimensions (probed automatically by `dr`). |

```bash
dr edit IMG_0042.CR3 --crop-ratio 7:5                     # == --set geometry.custom_ratio=7:5 / --aspect 7:5
dr edit IMG_0042.CR3 --crop-ratio 7:5 --switch-orientation  # -> 5:7 portrait
```

MCP: `{"patch": {"geometry": {"custom_ratio": [7, 5], "switch_orientation": true}}}`.
GUI: type `7:5` in the *Custom W:H* field → **Set**; **⇄ Orient** button or `Shift+X` switches orientation.

### RAW Highlight Reconstruction (Light tab → Exposure & Tone)

| id | range | default | effect |
| :--- | :--- | :--- | :--- |
| `highlight_recovery` | `0..1` | `0` | Rebuilds channels approaching sensor clip (`0.90..0.99` of white, scene-linear, pre-WB) as `Y × chroma`, where chroma comes from unclipped ring neighbours (3px) and `Y` is fitted to the pixel's still-reliable channels. Ratio-preserving and never darkens; fully blown pixels stay white. Pair with negative `highlights` to bring the recovered colour back into range. |

```bash
dr edit IMG_0042.CR3 --set highlight_recovery=1 --set highlights=-0.4   # alias: hl_recovery
```

<!-- develop-tools-wave:end -->

---

## 6. Exit Codes

| Code | Meaning |
| :--- | :--- |
| `0` | Success (all items ok or skipped cleanly) |
| `1` | Partial batch failure (check NDJSON `error` events) or `dr diff --assert` violation |
| `2` | Invalid flag, unknown parameter/preset, duplicate export output path, or out-of-range value |
| `3` | Input file/folder not found or unsupported format |
| `4` | RAW/image decode failure |
| `5` | Export/sidecar I/O error or concurrent `SIDECAR_CONFLICT` (pass `--force` to override) |
| `6` | GPU backend unavailable when `--backend gpu` was explicitly requested |

## Export & Output (2026-11 parity wave)

Capture One "Process Recipe" output options. They are **export-recipe options** (fields of `ExportOptions` / `ExportRecipeSpec.options`), not develop parameters, so they never appear in `dr schema` develop params; every option is reachable from the GUI Export view (`⌘⇧E`), `dr export`, `dr batch run` export targets, multi-recipe JSON (`--recipes` / MCP `recipes`), and MCP `darkrune_cull_or_export` (`action: "export"`).

### Output color space + embedded ICC profiles

- Color spaces: `srgb` (default), `display-p3`, **`adobe-rgb`** (Adobe RGB (1998): D65 primaries R .64/.33 · G .21/.71 · B .15/.06, pure `563/256` gamma, exact CIE matrix in linear light).
- A minimal pure-Rust **ICC v2.1 matrix/TRC profile** for the chosen space is embedded into every export: JPEG `APP2 ICC_PROFILE` (chunked ≤ 65519 B), PNG `iCCP` (zlib), TIFF tag `34675`, WebP `VP8X` + `ICCP`.
- The ICC profile is **kept even with `--strip-metadata` / `strip_metadata: true`** — it is color data (without it, P3 / Adobe RGB files are misread as sRGB), not camera/GPS metadata. Opt out with `dr export --no-icc` / MCP `embed_icc: false` / recipe JSON `"embed_icc": false`.

```bash
dr export shot.ARW -o out/shot.tif --to tiff16 --color-space adobe-rgb      # Adobe RGB + embedded ICC
dr export shot.ARW -o out/shot.jpg --color-space display-p3 --strip-metadata  # P3 ICC still embedded
```

### Output scaling (Capture One scaling modes)

| Mode | `dr export --resize` | JSON (`scale` in recipe/batch, `resize` in MCP) |
| :--- | :--- | :--- |
| Original (default; legacy `max_edge` still applies) | `original` | `{"mode":"original"}` |
| Fixed % (`1..=400`) | `50%` / `percent:50` | `{"mode":"percent","percent":50}` |
| Width | `width:1200` | `{"mode":"width","width":1200}` |
| Height | `height:800` | `{"mode":"height","height":800}` |
| Long Edge | `long:2048` | `{"mode":"long_edge","pixels":2048}` |
| Short Edge | `short:1080` | `{"mode":"short_edge","pixels":1080}` |
| Dimensions (fit box) | `1920x1080` / `fit:1920x1080` | `{"mode":"dimensions","width":1920,"height":1080}` |

- The governing edge lands exactly on the requested size, aspect ratio is preserved, and **images are never upscaled** unless `--allow-upscale` / `allow_upscale: true` (bounded to 400%, 32768 px, 200 MP). Resampling stays the linear-light Catmull-Rom filter.
- `--max-edge N` / `max_edge` keep working unchanged; combining them with a non-`original` `--resize` is a validation error (`--resize long:N` replaces `--max-edge N`). MCP accepts `resize` as a spec string or tagged object.

### Output sharpening (Off / Screen / Print)

- `--sharpen-mode off|screen|print` (MCP `sharpen_mode`, recipe `sharpen_mode`); amount stays `--output-sharpen` / `output_sharpen` `0..=1`, applied after scaling. `screen` (default) is the legacy 3×3 unsharp mask, so existing recipes render identically.
- `print` uses a Gaussian unsharp mask whose radius follows viewing distance and print resolution: `--print-distance-cm` (`10..=1000`, default `50`) and `--print-ppi` (`72..=1200`, default `300`); MCP/JSON `print_viewing_distance_cm`, `print_ppi`. Sigma ≈ 1 px at 50 cm / 300 ppi and grows with distance.

```bash
dr export shot.ARW -o prints/ --to tiff16 --resize 6000x4000 --sharpen-mode print --output-sharpen 0.5 \
  --print-distance-cm 80 --print-ppi 300 --color-space adobe-rgb
dr export shot.ARW -o web/shot.jpg --resize long:2048 --output-sharpen 0.25          # screen (default)
```

`dr batch run` export targets accept the same fields (`scale`, `allow_upscale`, `sharpen_mode`, `print_viewing_distance_cm`, `print_ppi`, `color_space`, `embed_icc`, `logo_watermark`). Multi-recipe specs (`--recipes` JSON, MCP `recipes`) carry them inside `options`; top-level flags fill recipes that keep their defaults. GUI: Export view → **Output Scaling & Sharpening** card (`Recipe` keeps each recipe's own setting).

### Image (logo) watermarks

- PNG / JPEG / WebP logo composited after scaling, sharpening and the text watermark, using **premultiplied-alpha "over" blending in linear light** (converted into the output gamut: sRGB / P3 / Adobe RGB).
- Fields (`logo_watermark` in recipe/batch JSON and MCP): `path` (required), `enabled` (default `true` in MCP), `opacity` `0..=1` (default `0.8`), `scale` = logo long edge as `%` of the exported long edge `1..=100` (default `15`), `position` (`bottom_right` | `bottom_left` | `top_right` | `top_left` | `center`, 3.5% margins), `offset_x` / `offset_y` in `%` of output width/height `-50..=50`.
- Safety: the path must be an existing **regular file** with a `.png` / `.jpg` / `.jpeg` / `.webp` extension, ≤ **64 MiB** and ≤ **50 MP**, content-sniffed as PNG/JPEG/WebP, and never the source photo (path or file identity). Validation runs before any output file is written (multi-recipe exports validate every recipe up front). MCP rejects unknown keys and out-of-range values.

```bash
dr export shot.ARW -o web/ --resize long:2048 --logo ~/brand/logo.png --logo-scale 12 \
  --logo-opacity 0.7 --logo-position bottom_right --logo-offset-x -1 --logo-offset-y -1
```

MCP: `{"action":"export","path":"shot.ARW","out":"web/shot.jpg","resize":"long:2048","logo_watermark":{"path":"/Users/me/brand/logo.png","scale":12,"opacity":0.7}}`. GUI: Export view → **Image Watermark** card (Choose Logo…, opacity, size, X/Y offset, anchor).

### Contact sheets

Render many photos (each developed from its sidecar recipe through the shared export renderer) as one labelled grid file in the chosen format, output color space, and embedded ICC profile. Destination must match the format extension; sources are never overwritten (`guard_not_source`), and an existing file is refused unless `--overwrite` / `overwrite: true`. Photos that fail to decode are reported (`failed`) and left as empty cells.

- CLI: `dr export <paths...> -o sheet.jpg --contact-sheet [--sheet-columns 1..12] [--sheet-cell 64..1600] [--sheet-caption none|filename|rating] [--sheet-title TEXT]` (≤ 500 photos; supports `--recursive`, `--picks`, `--min-rating`, `--to`, `--color-space`, `--no-icc`, `--dry-run`).
- MCP: `darkrune_cull_or_export` `{"action":"export","out":"/abs/sheet.jpg","contact_sheet":{"paths":[...≤200],"columns":4,"cell_px":360,"caption":"rating","title":"Client Proofs"}}`.
- GUI: Export view → **Contact Sheet** card (columns, captions, *Export Contact Sheet…*; renders the current catalog in the background).

```bash
dr export ./shoot --picks -o proofs/contact.jpg --contact-sheet --sheet-columns 5 --sheet-caption rating \
  --sheet-title "Client Proofs" --color-space display-p3
```
---

## Metadata, Keywords & Asset Management (2026-11 parity wave)

Descriptive IPTC metadata lives in the `.darkrune-edit.json` sidecar (`PhotoMeta.iptc`, `#[serde(default)]` — older sidecars load unchanged). Every edit is sanitized (control / bidi characters stripped, per-field length caps), recorded in `history` as `meta.<field>` diffs, and advances `revision`. Originals are never touched.

**Fields** (`dr meta fields` / MCP `action: "schema"`): `title`, `headline`, `caption`, `creator`, `creator_job_title`, `copyright`, `credit`, `source`, `usage_terms`, `city`, `state`, `country`, `job_id`, `instructions` (aliases: `description`, `author`, `rights`, …).

**Keywords** are hierarchical paths joined by `|` (`Places|Europe|Paris`; `>` is accepted on input). Max 256 keywords, depth 8, 128 chars per segment, case-insensitive de-dup. Removing `Places` removes it and all descendants; removing a bare leaf (`Paris`) removes any keyword ending in that leaf.

### CLI (`dr meta`)

```bash
dr meta get shots/ --recursive                       # all fields + keywords (JSON when piped)
dr meta set a.jpg b.CR3 --set title="Sunset" --set creator="Ada" --set caption=   # empty clears
dr meta set shots/ --patch '{"set":{"city":"Paris"},"add_keywords":["Places|Europe|Paris"]}'
dr meta keyword add shots/*.ARW -k "Places|Europe|Paris" -k "Golden Hour"
dr meta keyword remove a.jpg -k Places                # prefix → removes descendants too
dr meta keyword list shots/ [--flat]                  # per-keyword photo counts
dr meta copy hero.CR3 shots/ [--fields creator,copyright] [--merge-keywords] [--skip-empty] [--no-keywords]
dr meta xmp write shots/ [--overwrite]                # write <stem>.xmp sidecars
dr meta xmp import shots/ [--force]                   # import .xmp rating/label/keywords/IPTC into .darkrune-edit.json
```

All mutating subcommands accept `--from-stdin`, `-r/--recursive`, global `--dry-run`, and opt-in `--xmp` (also write `<stem>.xmp`) / `--xmp-overwrite`.

### MCP (`darkrune_metadata`)

`action`: `schema` | `get` | `set` | `add_keywords` | `remove_keywords` | `list_keywords` | `copy` | `write_xmp`. Targets: `path` or `paths` (≤ 500, existing supported photos, no `..`); omit both to target the photo open in the GUI (respects the live-edits toggle). `set` is an object `{field: string}`; keyword lists via `keywords` / `add_keywords` / `remove_keywords` / `clear_keywords`; `copy` takes `source` + optional `fields`, `copy_keywords`, `merge_keywords`, `skip_empty`. `xmp: true` syncs `<stem>.xmp`; `dry_run: true` writes nothing. Unknown arguments / fields fail with `UNKNOWN_ARGUMENT` / `UNKNOWN_FIELD`. Writes are pushed into the live GUI catalog so later GUI saves never clobber them.

```json
{"name":"darkrune_metadata","arguments":{"action":"set","paths":["/shoot/a.jpg"],"set":{"title":"Sunset"},"add_keywords":["Places|Europe|Paris"],"xmp":true}}
```

### GUI

Inspector **Meta** tab: all IPTC fields, keyword list (add with `Places|Europe|Paris`, comma-separated for several; remove with ×), **Apply** (saves sidecar), **Revert**, **Copy** and **Paste (N)** (pastes non-empty fields + merged keywords onto every photo in the current filtered view — Capture One "Copy metadata to selection"), and a **Sync .xmp sidecar** switch. The filmstrip / browser search also matches IPTC text and keywords.

### XMP sidecars

`<stem>.xmp` (Lightroom / Capture One convention, so a RAW+JPEG pair shares one) holds `dc:title/description/creator/rights/subject`, `lr:hierarchicalSubject`, `photoshop:Headline/AuthorsPosition/Credit/Source/City/State/Country/TransmissionReference/Instructions`, `xmpRights:UsageTerms`, `xmp:Rating` (`-1` = Reject) and `xmp:Label` (color tag). Writing is opt-in, atomic, and refuses to replace an `.xmp` written by another application unless `--xmp-overwrite` / `xmp_overwrite: true`. On folder scan, photos without a `.darkrune-edit.json` import rating, label, keywords and IPTC from an existing `.xmp`. The reader is bounded (1 MiB) and rejects DTD / entity declarations.

### Metadata embedded in exports

Every export path (GUI Export…, `dr export`, `dr batch run`, multi-recipe export, MCP `darkrune_cull_or_export`) embeds the source photo's metadata (from `.darkrune-edit.json`, else `<stem>.xmp`) as an XMP packet: JPEG APP1 (`http://ns.adobe.com/xap/1.0/`), PNG `iTXt` (`XML:com.adobe.xmp`), TIFF tag 700. WebP output is left unchanged. `strip_metadata` / `--strip-metadata` / the GUI "Strip EXIF metadata" switch disables embedding. Photos with no IPTC, rating or color tag export unchanged. Embedding is best-effort and never fails an export.

### Batch Rename

Rename photos in place (same folder) from a template combining the export Dynamic Naming tokens (`{ImageName}`, `{Counter}` 4-digit, `{Date}`, `{Camera}`, `{Lens}`, `{ISO}`, `{Variant}`) with IPTC tokens (`{Title}`, `{Headline}`, `{Creator}`, `{Copyright}`, `{Credit}`, `{City}`, `{State}`, `{Country}`, `{JobID}`, `{Keyword}` = first keyword's leaf, `{Rating}` = `3star`, `{ColorTag}`). Missing IPTC values render as `NoCreator`, `NoKeyword`, …; metadata braces are neutralized so values cannot inject tokens. RAW+JPEG same-stem siblings are renamed together (each keeps its extension), and `.darkrune-edit.json` + shared `<stem>.xmp` sidecars move with them. Any collision (existing file, or two photos → one name) aborts the whole plan; moves are no-clobber (hard-link + unlink) with per-group rollback.

```bash
dr rename shoot/ -t "{Date}_{Creator}_{Counter}"            # dry-run preview (default)
dr rename shoot/ -t "{Date}_{Creator}_{Counter}" --start 101 --apply
```

MCP: `darkrune_batch_rename` `{template, paths|path, start?, apply?: false}` → `{plan, renamed, applied}`; collisions return `RENAME_COLLISION`. GUI: Meta tab → **Batch Rename** (template field with live preview of the first three filtered photos; **Rename N photo(s)** applies to the current filtered view and updates catalog paths in place).

### Faceted filters & Smart Albums

Facets count photos per camera, lens, ISO bucket (`≤200`, `201–800`, `801–3200`, `3201–12800`, `>12800`), capture month (`YYYY-MM`), orientation (`landscape`/`portrait`/`square`), rating, flag, color tag, and ancestor-expanded keyword. Smart Albums are named `all`/`any` rule sets saved in `<session folder>/.darkrune-session.json` (atomic writes; ≤ 128 albums, ≤ 32 rules, names ≤ 64 chars). Rule fields: `min_rating`, `rating`, `flag`, `color_tag`, `keyword` (path, prefix or leaf), `camera`, `lens` (substring), `iso_at_least`, `iso_at_most`, `date` (prefix), `orientation`, `text` (filename + IPTC text).

```bash
dr facets shoot/ [-r] [--album "Paris Best"]
dr album save shoot/ --name "Paris Best" --rule min_rating=4 --rule keyword=Paris [--any]
dr album list shoot/            # with live member counts
dr album show shoot/ --name "paris best"
dr album delete shoot/ --name "Paris Best"
dr album schema
```

MCP `darkrune_albums`: `{action: "schema"|"facets"|"list"|"show"|"save"|"delete", folder, recursive?, name?, album?}` where `album` is `{"name", "match_mode": "all"|"any", "rules": [{"field": "min_rating", "value": 4}, …]}` (unknown rule fields rejected; `folder` must be a real directory without `..`; ≤ 20k photos per scan).

GUI: Meta tab → **Smart Albums & Facets**: album chips filter the filmstrip/browser (combined with the existing rating / color-tag / search filters; "All photos" clears), **Save** stores the current filmstrip filters (picks / min rating, color tag, search text) as a named album, and **Compute facets** shows clickable Rating / Camera / Orientation / Keyword facet chips that filter the view.
---

## Smart Adjustments & Auto Analysis (2026-11 parity wave)

All analysis runs on the same decoded linear proxy and CPU color science as exports
(`darkrune_core::smart`, `darkrune_core::auto_adjust`). Results are applied as sparse
`RecipePatch`es through the normal mutation path (undo history, `preset_name` cleared,
monotonic sidecar `revision` + `history`). No new develop parameters are introduced — every
tool writes existing params (`exposure`, `temperature`, `tint`, …).

### Smart Adjustments (match exposure / WB to a reference)

Measures the **reference** photo as developed (trimmed-mean `log2` luminance over a midtone
mask, plus a grey-world/white-patch neutral balance) and solves each target's `exposure`
(and with `--wb` `temperature`/`tint`) with a fixed-point solver that re-evaluates the full
target recipe, so contrast/curves/levels/profiles are honoured.

```bash
# Match brightness of a set to A.ARW (reference itself is skipped if listed)
dr smart --reference A.ARW B.ARW C.ARW
# Also match white balance; preview first, cap per-photo change at ±2 EV
dr smart --reference A.ARW ./shoot --wb --max-delta 2 --dry-run
# White balance only
dr smart --reference A.ARW B.ARW --wb --no-exposure
```

JSON items report `exposure.before/after`, `temperature`, `tint`, `wb_kelvin`,
`residual_ev`, `residual_balance`, `clamped`, the applied `patch`, and `changed` diffs.

MCP `darkrune_smart_adjust` (max **64** targets per call):

```jsonc
{ "reference": "/shoot/A.ARW", "targets": ["/shoot/B.ARW", "/shoot/C.ARW"], "wb": true, "dry_run": true }
// Omit `reference` to use the active GUI photo; omit `targets` to adjust the active GUI photo (live, Cmd+Z undoable).
```

GUI: **Image → Smart Adjustments** → *Set as Smart Reference*, *Match Exposure*,
*Match Exposure & White Balance* (current photo, undoable), and *Apply Smart Adjustments
[+ WB] to Selection (Filtered Photos)* (runs on a background thread over the browser's
filtered photos and saves their sidecars; photos edited meanwhile are skipped).

### Configurable Auto Adjust (`⌘L`) + Auto Rotate / Auto Keystone

Tools: `wb` (temperature/tint), `exposure`, `hdr` (highlights/shadows), `contrast`, `levels`
(master black/white, configurable clip), `rotate` (→ `geometry.straighten_deg`, `±45°`),
`keystone` (→ `geometry.keystone_vertical` / `keystone_horizontal`), `dehaze` (→ `dehaze`) and `ca`
(→ `lens.chromatic_aberration`), both described below. Groups: `tone` =
exposure+contrast+hdr; `all` = the persisted checklist (default `wb, exposure, hdr, contrast,
levels` — geometry off, like Capture One).

The checklist lives in `~/.config/darkrune/settings.json`:

```json
"auto_adjust": { "tools": ["wb", "exposure", "hdr", "contrast", "levels"], "levels_clip_bps": 10 }
```

(`levels_clip_bps` = Auto Levels clip threshold in basis points, `10` = `0.1%`, max `500`).

```bash
dr edit shot.ARW --auto all                          # run the persisted checklist
dr edit shot.ARW --auto all --auto-tools wb,exposure # override the checklist for this call
dr edit facade.jpg --auto rotate,keystone --dry-run  # horizon + converging-line correction
```

`dr edit` JSON items include an `auto` object: `applied`, `skipped` (tool + reason, e.g. no
dominant lines on a portrait), and `straighten` / `keystone` estimates (`confidence`,
`edge_samples`, measured convergence, `clamped`).

MCP `darkrune_edit_photo`: `"auto": ["rotate", "keystone"]` and/or `"auto": ["all"], "auto_tools": ["wb", "levels"]`
(arrays of ≤16 strings; unknown modes fail with `VALIDATION_ERROR`). The response carries the same `auto` object.

Geometry detection renders the oriented frame through the real crop/rotate/flip mapping, so
90° rotations and flips are respected; run `rotate` before `keystone` (both in one call do this).

GUI: **Image → Configurable Auto Adjust** → *Auto Adjust* (`⌘L`), *Auto Rotate (Straighten)*,
*Auto Keystone*, and the persisted *Auto Adjust Checklist* (checkable tools). The `A` buttons
on the **ROTATE & FLIP** and **KEYSTONE** cards (Lens tab) run Auto Rotate / Auto Keystone.
All GUI auto actions are single undoable steps.

### Levels Shadow/Highlight eyedroppers, Target Levels & configurable Auto Levels

Picks sample the raw linear pixel at normalised **cropped-output** `x,y` (geometry/lens aware)
and compute the value entering the Levels stage (after profile, WB/exposure, tones, contrast),
so the picked tone lands exactly on the target. `master` sets RGB input black/white (from the
brightest channel); `rgb` sets per-channel R/G/B points (neutralising casts). Target Levels
(`target_black` `0..=0.5`, `target_white` `0.5..=1`) set the matching output points.

```bash
dr levels pick shot.ARW --black 0.12,0.88 --white 0.64,0.21               # master
dr levels pick shot.ARW --white 0.64,0.21 --channel rgb --target-white 0.96 # neutral highlight
dr levels auto ./shoot/*.ARW --clip-pct 0.5                                # Auto Levels, 0.5% clip
```

MCP `darkrune_edit_photo`:

```jsonc
{ "path": "/shoot/a.ARW", "levels_pick": { "black": [0.12, 0.88], "white": [0.64, 0.21], "channel": "master", "target_white": 0.97 } }
```

GUI: **LEVELS** card header `◐` (shadow) / `○` (highlight) eyedroppers — click the photo
(Esc cancels). With the RGB tab active they set master points; with R/G/B active they set
per-channel points. The card's current output points act as Target Levels. The `A` button and
`⌘L` Levels use the configured clip (`settings.json → auto_adjust.levels_clip_bps`).

### Auto Dehaze (dark-channel prior)

`dehaze` (alias `haze`) is an Auto tool that sets the existing `dehaze` slider (`0..=1`). It
measures haze density as the perceptual median of the normalised dark channel (He et al.) of
the photo **as it enters the Dehaze stage**, which is after WB, exposure, tones, contrast and
Levels, including any of those changed in the same Auto run. Density at or below a typical
haze-free photo (`0.32`) sets `0`. Density at dense fog (`0.75`) or above sets `1`
(`clamped: true`). Flat or empty frames are skipped. The estimator is not in the default
checklist; add it to `auto_adjust.tools` to include it in `⌘L`.

```bash
dr edit landscape.ARW --auto dehaze --dry-run       # → auto.dehaze { dehaze, haze_before, haze_after, airlight, clamped }
dr edit landscape.ARW --auto all --auto-tools wb,exposure,dehaze
```

MCP `darkrune_edit_photo`: `"auto": ["dehaze"]` (also valid in `auto_tools`). The response carries
`auto.dehaze`. GUI: the `A` button on the **CLARITY & DEHAZE** card (Detail tab),
**Image → Configurable Auto Adjust → Auto Dehaze**, and the *Dehaze* checklist entry.

### Auto CA Analyze (lateral chromatic aberration)

`ca` (alias `chromatic_aberration`) sets the existing `lens.chromatic_aberration` slider
(`-1..=1`). The lens stage samples red at radial scale `1 + k` and blue at `1 − k`, where
`k = value × 0.008`. The analyzer looks at strong off-centre radial edges and searches for the
red and blue scales that best match green, using zero-mean NCC with coarse-to-fine search and a
parabolic refinement. It averages the channels it trusts (peak NCC `≥ 0.6`) into one value.
Frames with no off-centre colour edges are skipped. The estimate is absolute: it is measured on
the source buffer, so `lens.distortion` and geometry do not affect it.

```bash
dr edit wide.ARW --auto ca --dry-run   # → auto.ca { chromatic_aberration, red_scale, blue_scale, red_ncc, blue_ncc, edge_samples, clamped }
```

MCP `darkrune_edit_photo`: `"auto": ["ca"]` (also valid in `auto_tools`). The response carries
`auto.ca`. GUI: the `A` (Analyze) button on the **LENS CORRECTION** card (Lens tab),
**Image → Configurable Auto Adjust → Auto CA Analyze**, and the *Chromatic Aberration*
checklist entry.
---

## Styles Interop, Viewer & Culling (2026-11 parity wave)

### Capture One `.costyle` / `.costylepack` import

Imported styles become **regular User Styles** (`~/.config/darkrune/styles/<slug>.json`) and are then used with `dr style apply` / `darkrune_manage_workflow` `style_apply` like any other.

```bash
dr style import "Warm Matte.costyle"            # single style
dr style import Looks.costylepack --dry-run     # report only, nothing written
dr style import Looks.costylepack --overwrite   # replace styles with the same slug
```

- GUI: Style tab → **User Styles** → **Import Capture One Style…** (status bar shows mapped / unsupported / unknown counts).
- MCP: `darkrune_interop` `{ "action": "style_import", "path": "/abs/Looks.costylepack", "overwrite": false, "dry_run": false }`. `path` must be a regular file (no symlinks, no `..`) ending in `.costyle`/`.costylepack`.
- Every `<E K=… V=…/>` key is reported in exactly one bucket per style: `mapped` (with Darkrune `target` + `converted` value), `ignored` (metadata such as `Name`/`UUID`; geometry such as `Rotation`/`Flip`/`Crop` is never imported), `unsupported` (known C1 tools without a faithful mapping — absolute Kelvin WB, Color Editor `ColorCorrections`, ICC/film curve, lens/keystone, method selectors, B&W — and invalid values), or `unknown`. Nested `E` entries (style layers) are counted in `warnings`.
- Existing styles are **skipped** unless `--overwrite` / `overwrite: true`; `dr style import` exits `1` when any style was skipped.
- Value scales (C1 → Darkrune): `Exposure` EV 1:1; `Contrast`, `Brightness`, `Saturation`, `Clarity(Amount)`, `ClarityStructure`, `Dehaze` → `v/100`; `HighlightRecovery` → `highlights = −v/100`; `ShadowRecovery` → `shadows = v/100`; `WhiteRecovery` → `whites = −v/100`; `BlackRecovery` → `blacks = v/100`; `Vignetting` EV → `vignette = v/4`; `FilmGrainAmount`/`FilmGrainGranularity` → `grain`/`grain_size = v/100`; `UsmAmount` → `sharpen = v/1000`; `UsmRadius` px 1:1 (clamped `0.5..=4`); `UsmThreshold` → `v/10`; `UsmHaloSuppression` → `v/100`; `NoiseReductionLuminance`/`Color` → `v/100`; `ColorBalance{,Shadow,Midtone,Highlight}` `r;g;b` gains → master/shadows/midtones/highlights wheel via the exact inverse of Darkrune's wheel gain model; `GradationCurve{,Red,Green,Blue,Y}` `x,y;x,y…` (0..1 or 0..255) → `curves.{rgb,red,green,blue,luma}`; `LevelsShadow`/`LevelsHighlight` (0..255) → `levels.in_black`/`in_white`, `LevelsMidtone` gamma → `levels.in_mid = log2(g)`, `LevelsTargetShadow`/`Highlight` → `out_black`/`out_white` (an `r;g;b` triplet is applied per channel).
- Safety: 1 MiB per style, 32 MiB per pack, ≤512 ZIP entries, ≤64 MiB total inflated (checked before inflating, inflate output hard-limited, CRC-32 verified), stored/deflate only, encrypted/Zip64/multi-disk rejected, nothing extracted to disk. XML `<!DOCTYPE`/`<!ENTITY`/CDATA are rejected and only the 5 predefined entities + numeric references are decoded.

### Per-tool presets (Tone Curve & Levels)

One shared table (`crates/core/src/tool_presets.rs`) drives GUI, CLI and MCP.

- Curve presets: `linear`, `medium_contrast`, `strong_contrast`, `film_fade`, `matte`, `cross_process` (per-channel R/G/B), `brighten`, `darken`, plus user presets `user:<slug>` (`~/.config/darkrune/curve_presets/<slug>.json`). Applying sets **all five** curve channels (unspecified channels reset to identity).
- Levels presets (master; per-channel levels reset): `neutral`, `expand_range`, `crush_blacks`, `faded_print`, `brighten_mids`, `darken_mids`.

```bash
dr tool-preset list                                   # built-ins + user curve presets (JSON when piped)
dr edit photo.ARW --curve-preset film_fade --levels-preset expand_range
dr edit photo.ARW --curve-preset user:my_fade
dr tool-preset save-curve photo.ARW --name "My Fade"  # refuses to replace unless --overwrite
```

- GUI: Light tab → Tone Curve → **Curve Presets** disclosure (pills + "Save curve as…"); Levels → **Levels Presets**. Each application is a single undoable step.
- MCP `darkrune_interop`: `{ "action": "tool_preset_list" }`, `{ "action": "tool_preset_apply", "path"?: "...", "curve_preset"?: "matte", "levels_preset"?: "faded_print" }` (omit `path` for the open GUI photo; honours the live-edit setting, records history), `{ "action": "curve_preset_save", "name": "My Fade", "path"?: "...", "overwrite"?: false }`.

### Group Similar (near-duplicate culling stacks)

Read-only grouping of near-duplicate frames: 64-bit perceptual **dHash** on a 64 px thumbnail (9×8 luma grid) plus **capture-time proximity** (EXIF `DateTimeOriginal`, falling back to file modification time). Two frames link when the hash Hamming distance is `<= threshold` (default `10` of 64 bits) **and** their capture times are within `max_time_gap_secs` (default `30`; skipped when unknown or `ignore_time`). Stacks are the transitive groups (≥ 2 frames, first frame = representative).

```bash
dr cull ./shoot --group-similar                      # JSON: { groups: [{count, representative, members}], unhashed, ... }
dr cull ./shoot --group-similar --threshold 6 --max-gap 5
dr cull ./shoot --group-similar --ignore-time         # hash only
```

- `--group-similar` never mutates sidecars and conflicts with `--rate/--pick/--reject/--unflag/--color-tag`.
- MCP `darkrune_interop`: `{ "action": "group_similar", "folder": "/abs/shoot" }` or `{ "action": "group_similar", "paths": [...], "threshold": 8, "max_time_gap_secs": 10, "ignore_time": false }` (≤ 5000 photos; folder non-recursive, no symlinks / `..`).
- GUI: Grid Browser header → **Group Similar** switch. Collapsed stacks show only their representative with a `▣ n` badge (grid + filmstrip); click the badge to expand (`k/n` badges) or collapse.

### Full-screen Slideshow

Cycles the currently **filtered** photos (respects All / Picks / ★ / color-tag / search filters) full-screen with a crossfade.

- GUI: **View → Slideshow**. `Space` pause/resume, `←`/`→` (or `↑`/`↓`) step with wrap-around, `Esc` exits and restores the inspector / filmstrip / grid layout. Default 4 s per slide (`1..=60`).
- CLI: `dr open ./shoot --slideshow [--interval 6]` (launches the GUI with `--slideshow --slideshow-interval=6`).
- MCP `darkrune_interop` (GUI-hosted server only; headless `dr mcp` returns `NO_GUI`): `{ "action": "slideshow_start", "interval_secs": 5 }`, `{ "action": "slideshow_stop" }`.

### CMYK color readout

Naive, device-independent **full-GCR** CMYK from display sRGB (not an ICC press profile): `K = 1 − max(R′,G′,B′)`, `C = (1 − R′ − K)/(1 − K)` (likewise M/Y), reported in percent.

- GUI: click the histogram probe's `RGB · HSL · Lab` caption (or **View → Probe Readout: CMYK**) to switch the probe to `CMYK C0 M18 Y32 K22`.
- CLI: `dr inspect photo.jpg --sample 0.5,0.4` now includes `sample.cmyk` (`[c, m, y, k]` percentages).
- MCP `darkrune_interop`: `{ "action": "color_readout", "x": 0.5, "y": 0.4, "path"?: "..." }` → `srgb`, `rgb8`, `hsl`, `lab`, `cmyk` of the developed pixel.

### Composition guides: Golden Spiral & Golden Triangles

`geometry.grid` adds `spiral` (aliases `golden_spiral`, `fibonacci`) and `triangles` (`golden_triangles`) alongside `none | thirds | golden | diagonal`. These are viewer-only crop-mode overlays: they never change pixels or exports. `geometry.grid_orientation` (`u8`, `0..=7`, default `0`) holds orientation bits: `1` = flip horizontal, `2` = flip vertical, `4` = transpose (the spiral is fitted along the other edge). Triangles use only the flip bits. The GUI **↻ Rotate** button applies a true quarter turn of the guide (`rotate_grid_orientation`). Old sidecars without the field load as `0`. Values outside `0..=7` are rejected by `dr edit` / `set_param_by_str`, and masked to 3 bits in `RecipePatch`.

- GUI: Crop tab → **COMPOSITION GRID** card. The first row has `Off · Thirds · Golden · Diag`, the second has `Spiral · Triangles`, and when one of those two is active an orientation row appears with **Flip H** / **Flip V** / **↻ Rotate**. The spiral row is the only one with Flip V and Rotate. The titlebar **Overlays ▾ → Composition Grid** cycles through all six modes.
- CLI: `dr edit photo.jpg --set geometry.grid=spiral --set geometry.grid_orientation=5`. `dr cli search spiral` finds the orientation parameter.
- MCP: `darkrune_edit_photo` with `"patch": {"geometry": {"grid": "GoldenSpiral", "grid_orientation": 1}}`, or `"set": {"geometry.grid": "triangles", "geometry.grid_orientation": 1}`.

### Keyboard shortcut cheat sheet

All three surfaces share one table, `darkrune_core::shortcut_sheet`. It holds the 16 customizable single-key bindings (with user overrides from `~/.config/darkrune/settings.json` → `"shortcuts"`) plus the fixed ⌘ / ⌥ / slideshow bindings. Each row has `section`, `keys`, `action`, an optional `id`, and `customized`. The HTML output is a single self-contained page: no scripts, no external resources, light/dark and print styles.

- GUI: **Settings → Shortcuts & Workflow → Keyboard Shortcuts → Export Shortcuts…**. This opens the native save panel and uses the live bindings. If the file name has no extension, `.html` is added.
- CLI: `dr shortcuts` prints JSON rows, or a readable table with `--format text`. `dr shortcuts --html keys.html [--overwrite] [--settings FILE]` writes the page. An existing file fails with `OUTPUT_EXISTS` (exit 5) unless you pass `--overwrite`.
- MCP `darkrune_interop`: `{ "action": "shortcuts", "out"?: "/abs/keys.html", "overwrite"?: false }`. `out` must end in `.html` / `.htm`, sit in an existing directory, and contain no `..`. It is never written through a symlink.

### Browser List View

The GUI session browser (`G`) has a **Grid | List** switch on its second header row. List View shows one compact row per photo with these columns:

- thumbnail
- file name
- camera · lens
- rating: clickable stars, and clicking the current rating clears it
- Pick / Reject flag
- color tag
- **EDITS**: the number of modified tool groups (`modified_recipe_groups`), plus `V<n>` when the photo has variants

List View uses the same All / Picks / ★3+ filters, color-tag filters, search and Group Similar stacks as the grid. Clicking a row opens that photo, and rejected rows are dimmed.

List View is a GUI layout only. Agents get the same per-photo data from `dr session scan <folder>` (folder-wide) or MCP `darkrune_inspect_photo` (per photo). Ratings, flags and tags are changed with `dr cull`, or with `darkrune_cull_or_export` over MCP.

## AI-Assisted Culling & Dust Removal (2026-11 parity wave 2)

One shared implementation drives GUI, CLI and MCP: `crates/core/src/cull_score.rs` (scores), `crates/core/src/dust.rs` (dust), `crates/decode/src/cull_assist.rs` (decode glue) and `crates/decode/src/vision_faces.rs` (Apple Vision faces).

### AI Assisted Review scores

Every photo is scored on a fixed **768 px** sRGB preview, so numbers are comparable across resolutions:

| Field | Meaning |
| --- | --- |
| `sharpness` | 0–100 focus score = `100·(1−e^(−v/ref))` of the mean Laplacian variance of the sharpest 10% of 32 px tiles (shallow depth of field is not penalised) |
| `global_sharpness` | same mapping on the whole-frame Laplacian variance |
| `subject_sharpness` / `subject_source` | focus score inside the union of Apple Vision face boxes (+10%), `"face"`; `null` when no face |
| `effective_sharpness` | `subject_sharpness` when present, else `sharpness` — used for sorting and auto-reject |
| `verdict` | `sharp` (≥ 45), `soft` (20–45), `blurry` (< 20) |
| `motion_blur` / `motion_angle_deg` | soft frame whose gradients share one orientation (structure-tensor `coherence ≥ 0.45`); angle = streak direction |
| `highlights_clipped_pct` / `shadows_clipped_pct` / `exposure_flags` | % of pixels with max channel ≥ 0.996 / ≤ 0.008; flags at ≥ 1% / ≥ 2% |
| `faces[]` | `bbox` (normalised, top-left origin), `left_ear` / `right_ear` (eye aspect ratio = contour extent across ÷ along the eye axis; open ≈ 0.3–0.55), `eyes_closed` (mean EAR < 0.2) |
| `eyes_closed` | `true` when any face has closed eyes; `null` without faces |
| `face_detection` | `ok`, `unavailable` (non-macOS / no Vision), or `error` |
| `badges` | `blur`, `soft`, `motion`, `eyes closed`, `clipped` (what the GUI shows) |

```bash
dr cull ~/Shoot --score                                   # JSON per photo (input order)
dr cull ~/Shoot --score --sort sharpness                  # sharpest first
dr cull ~/Shoot --score --auto-reject-below 25            # DRY RUN: lists reject candidates
dr cull ~/Shoot --score --auto-reject-below 25 --reject-eyes-closed --apply   # writes Reject flags
```

- `--auto-reject-below` without a value uses `25`. Nothing is written unless `--apply` (and the global `--dry-run` still wins). Max 2000 photos per call.
- GUI: Grid browser → **AI Review** switch (scores the session in the background) → `blur 12` / `soft 31` / `motion` / `eyes closed` / `clipped` badges on grid & filmstrip cards; second header row: **Sort: Sharpness / Name**, **Reject blurry < 25** (sets Reject through the normal flag + sidecar path), **Undo reject** (restores the previous flags).
- MCP `darkrune_cull_assist`:
  - `{ "action": "score", "paths"?: [..≤64], "sort"?: "sharpness" }` (omit `paths` for the active GUI photo).
  - `{ "action": "auto_reject", "paths"?: [...], "threshold"?: 25, "include_eyes_closed"?: false, "dry_run"?: true }` — **dry run by default**; with `dry_run: false` writes Reject flags and updates the live GUI.

### Auto Dust Removal (Remove Dust)

Finds sensor-dust shadows on the **undeveloped** linear luminance (≤ 1600 px): difference of Gaussians (σ 0.8 / 10 px) → local maxima → region grow, gated on size (radius 1–28 px), contrast (sensitivity-dependent floor, ≤ 35% ceiling so real dark objects are ignored), roundness (second moments), and a smooth, brighter surrounding annulus (rejects skin/foliage texture and edges). The best spots (≤ `max_spots`, ≤ 16 heal slots) become ordinary **Spot Heal** stamps with ids `dust-1…`, `mode: heal`, `feather: 0.5`, and a donor `source` chosen from 8 directions as the smoothest matching patch that avoids other dust — so rendering goes through the existing GPU/CPU heal pipeline (parity for free).

- Re-running replaces previous `dust-*` stamps; manual stamps are kept and dust overlapping them is skipped.
- `sensitivity` `0..=1` (default `0.5`): higher finds fainter spots on slightly more textured backgrounds.

```bash
dr heal auto-dust IMG_0420.CR3                     # adds dust-* stamps (history recorded)
dr heal auto-dust IMG_0420.CR3 --sensitivity 0.8 --max-spots 8 --dry-run
dr heal copy-dust --from IMG_0420.CR3 IMG_0421.CR3 IMG_0422.CR3   # same sensor dust on other frames
```

- GUI: Layers tab → **HEAL & CLONE** → **Remove Dust (⌥O)** (single ⌘Z-undoable step) and **Copy Dust → N** (copies the active photo's `dust-*` stamps to the other photos visible in the browser, with history).
- MCP `darkrune_cull_assist`:
  - `{ "action": "detect_dust", "path"?: "...", "sensitivity"?: 0.5, "max_spots"?: 16, "dry_run"?: false }` — omit `path` for the active GUI photo (live canvas, ⌘Z); honours the live-edit setting.
  - `{ "action": "copy_dust", "from"?: "...", "targets": [..≤64], "dry_run"?: false }` — the source itself is skipped.
## Proofing, Normalize & Color Tools (2026-11 parity wave 2)

### Soft proofing (View → Proof Profile)

Soft proofing simulates an output space **in the viewer only**. It never changes the recipe, sidecars or real exports. The GPU applies it as the last stage of `develop.wgsl` (`apply_soft_proof`), and `darkrune_core::soft_proof` is the CPU reference. GPU and CPU agree within `< 2e-3`, pinned by `soft_proof_gpu_matches_cpu_reference`.

| Proof | What it shows |
|-------|---------------|
| `srgb`, `display-p3`, `adobe-rgb` | Converts to the proof primaries (the same matrices as the ICC/export path), clips to `[0, 1]` and converts back. The film curve already keeps develop output inside the sRGB cube, so these proofs look identical for in-gamut colours. The gamut warning flags anything that would clip. |
| `cmyk` | A **naive** print simulation, not an ICC press profile. Steps: full-GCR separation, an impure-ink separation solve, a total ink limit (`ink_limit_pct`, `150..=400`, default `240`), then a warm paper white and a 90% maximum black density. You see paper contrast and saturated-colour loss. The gamut warning flags colours the inks cannot reach (more than 0.04 paper-relative error) and pixels that hit the ink limit. Neutrals never warn. |

Out-of-gamut pixels are painted magenta when **Gamut Warning** is on.

- **GUI:**
  - **View → Proof Profile** has: Soft Proof toggle, sRGB / Display P3 / Adobe RGB (1998) / CMYK (naive print), and Gamut Warning.
  - The titlebar **Overlays ▾** popover has **Soft Proof** and **Gamut Warning** toggles and a **Proof Space** picker.
  - Turning proofing on picks the current export recipe's colour space.
  - A `PROOF …` HUD pill shows while proofing is active.
  - To preview it: `--scene soft-proof`.
- **CLI:** `dr preview photo.jpg -o /tmp/proof.jpg --proof cmyk --gamut-warning --ink-limit 260`. Accepted `--proof` values are `srgb`, `display-p3`, `adobe-rgb`, `cmyk` and `off`. The render goes through the shared export path. The JSON result gains `"proof": {profile, gamut_warning, ink_limit_pct, out_of_gamut_pct, viewer_only: true}`. Passing `--gamut-warning` / `--ink-limit` without `--proof` is a validation error.
- **MCP:** `darkrune_preview_photo` with `"proof": "cmyk"`, plus optional `"gamut_warning": true` and `"ink_limit_pct": 260`. The inline JPEG is the proofed render, and `structuredContent.proof` reports `out_of_gamut_pct`.

### Normalize (Color tab)

Normalize makes a picked colour neutral grey, or matches it to a saved target colour. It does this by solving White Balance `temperature` / `tint` through the **real CPU develop pipeline** (`darkrune_core::normalize`): it runs a Newton iteration with a finite-difference Jacobian, so contrast, curves, colour balance and profiles applied after WB are all taken into account.

- Only colour is matched. Luminance is left to the exposure tools.
- WB range is limited: temperature/tint `±1` ≈ `±0.9` stops of R/B. When a cast is stronger than that, the result reports `clamped: true` together with the remaining `residual`.
- The edit is a normal undoable recipe change that sets `temperature`, `tint` and `wb_preset: custom`. No new recipe fields are added.

- **GUI:** Color tab → **NORMALIZE** card.
  - **Normalize** arms an eyedropper. Click the colour that should be neutral; the result is averaged over a 5×5 patch.
  - **Pick Target** stores the developed display colour under the cursor as the target.
  - **Grey** clears the target.
  - Esc cancels an armed eyedropper.
- **CLI:** `dr normalize photo.jpg --at 0.42,0.61 [--target 200,170,150] [--radius 2] [--force] [--agent NAME]`.
  - `--at` is in normalised cropped-output coordinates.
  - `--target` takes display sRGB as `0..1` or `0..255`.
  - The command saves the sidecar with history and an optimistic revision check, and honours `--dry-run`.
  - The JSON result contains `normalize: {temperature_before/after, tint_before/after, source_before_srgb, source_after_srgb, target_srgb, residual, iterations, clamped}` and `changed`.
- **MCP:** call `darkrune_edit_photo` with `"normalize": {"at": [x, y], "target"?: [r, g, b], "radius"?: 0..=8}`. Omit `path` to work on the live GUI canvas, which supports ⌘Z undo. Unknown fields and out-of-range values are rejected.

### Enlarged single colour wheels (GUI)

The Color tab → **COLOR BALANCE** switcher has five tabs: `3-Way · Master · Shadow · Mid · High`. Shadow, Mid and High each show one large wheel with hue/sat readout and a full-width Lightness slider, the same layout as Master. This only changes the layout: there are no new parameters. Agents keep using `shadows_wheel` / `midtones_wheel` / `highlights_wheel` / `master_wheel` through `dr edit --set` or MCP `darkrune_edit_photo`. To preview it: `--scene color-midtone`.
## Layers & Masking (2026-11 parity wave 2)

Capture One 16.x Magic Brush, Refine Mask, Auto Mask brush, Copy Mask From and per-mask Feather, plus a raised
limit of **16 adjustment layers** (4×4 atlas of 512² mask tiles, `2048×2048` R8). All
operations go through one shared core entry point (`darkrune_core::mask_ops::apply_mask_op`),
so GUI, CLI and MCP produce byte-identical recipes.

**Parity & determinism.** Magic Brush, Refine Mask and the Auto Mask brush are baked once on the CPU into a
`512×512` `raster_mask` (like AI masks) from a deterministic `512²` CIE Lab guide of the *source*
image (`mask_guide_from_image`, CLI/MCP use the 1024-px proxy). The parameters are stored on the
mask item as `source` provenance (`source.magic = {seed, tolerance, contiguous}`,
`source.refine = {radius, epsilon}`), so the same image + parameters always give the same bytes.
Feather is applied while baking the layer mask atlas, which `develop.wgsl` and `export.rs` sample
identically (GPU↔CPU parity < 2e-3, covered by the engine parity test with 16 layers).

**New mask-item fields** (both `#[serde(default)]`, omitted when unset; old sidecars load):
`feather` (Gaussian sigma as a fraction of the image edge, `0..=0.1`) and `source` (provenance).

| Operation | GUI (Layers tab) | CLI | MCP `darkrune_edit_layers` |
|---|---|---|---|
| Magic Brush | **Magic Brush** tool in MASK TOOLS: click = add, ⌥Click = subtract; Tolerance ΔE capsule, Contiguous/Global, + Add/− Subtract. Creates a "Magic Brush" layer when none is selected | `dr layer magic <photo> --at x,y [--layer N\|ID] [--tolerance 1..100 (12)] [--global] [--subtract] [--feather 0..0.1]` (default is a **contiguous** flood fill like the GUI and MCP; pass `--global` for a whole-frame colour select) | `action: "magic_brush"`, `at: [x, y]`, optional `index`/`layer_index`/`id` (omit → new layer), `tolerance` (12), `contiguous` (**default `true`**), `subtract`, `feather` |
| Refine Mask | **Refine Mask** / **Refine Again** button on each spatial mask item | `dr layer refine <photo> --layer N [--mask M] [--radius 1..32 (8)] [--epsilon 0.00001..0.25 (0.01)]` | `action: "refine_mask"`, `index`, optional `mask`, `radius`, `epsilon` |
| Copy Mask From | **Copy Mask From Layer** pills (one per other layer) + **Invert Copy** toggle under COMBINE MASKS | `dr layer copy-mask <photo> --from A --to B [--invert]` | `action: "copy_mask"`, `from`, `to`, `invert` |
| Feather | **Mask Feather** slider on every mask item | `dr layer feather <photo> --layer N [--mask M] --amount 0..0.1` | `action: "mask_feather"`, `index`, optional `mask`, `amount` |
| Auto Mask brush | **Auto Mask** toggle (+ Auto Mask ΔE) under Brush (B) / Erase (E); the stroke is applied edge-aware when the mouse is released | `dr layer auto-brush <photo> --layer N --dab x,y [--dab x,y …] [--radius 0.06] [--hardness 0.5] [--opacity 1] [--erase] [--tolerance 12]` | `action: "auto_brush"`, `index`, `strokes: [{x, y, radius, hardness, opacity, erase}]` (1..=1024), `tolerance` |

Semantics:

- **Magic Brush** selects guide cells whose CIEDE2000 ΔE to the seed colour (3×3 mean) is within
  `0.8·tolerance` (full weight), fading to 0 at `1.2·tolerance`. Contiguous mode keeps only cells
  4-connected to the seed. Adds a mask item with op `add` or `subtract`; max 4 masks per layer.
- **Refine Mask** runs an edge-aware guided filter (He et al.) of the mask against image
  luminance and converts the item to a pixel (`raster_mask`) mask, preserving op, inversion,
  feather and any magic provenance. Luma Range masks are live and cannot be refined. Omitting
  `mask` refines every spatial mask on the layer.
- **Copy Mask From** *replaces* the destination's masks with an exact, editable copy of the
  source's; `invert` sets the destination's layer inversion opposite to the source so the copy is
  the exact complement (including live Luma Range items).
- **Feather** blurs the rasterised mask item (triple-box Gaussian) before combining.
- **Auto Mask brush** multiplies each dab's falloff by the colour similarity (CIEDE2000, same
  0.8/1.2·tolerance ramp as Magic Brush) to the colour under the dab centre, and paints into the
  layer's Auto Mask raster item (created on first use; later strokes are added to it). Every dab
  and the tolerance are kept in `source.auto_brush`. One CLI / MCP request may cover at most
  `64 × 512²` dab×texel evaluations (sum of each dab's bounding box on the 512² mask tile, about
  64 full-frame `radius: 0.5` dabs); larger requests fail with `VALIDATION_ERROR` — split them
  or use smaller radii.

Agent recipe — darken a blue sky, protecting the subject:

```bash
dr layer magic photo.jpg --at 0.5,0.08 --tolerance 18 --feather 0.01
dr layer refine photo.jpg --layer 0 --radius 8 --epsilon 0.005
dr layer update photo.jpg --index 0 --set exposure=-0.5 --set saturation=0.15
dr preview photo.jpg --out /tmp/sky.jpg
```

Limits: 16 adjustment layers (was 8), 4 masks per layer, all MCP numbers range-checked and
indices bounds-checked; unknown arguments are rejected.

## Curve Point Picker (2026-11 parity wave 3)

### Pick Curve Point (Tone Curve eyedropper)

Capture One's *Pick Curve Point*: sample a pixel and add a control point on a curve tab at the
value that pixel has **at the tone-curve stage** (after WB/Exposure, Tones, Contrast, Levels and
Dehaze — the exact CPU pipeline used by exports, `darkrune_core::curve_pick`). Inputs are in
the curve's perceptual (gamma 2.2) space: Luma sees `linear^(1/2.2)`, R/G/B see the Luma-curved
channel, RGB sees the R/G/B-curved channels (RGB/Luma collapse channels with Rec.709 weights).

- If an existing point lies within `0.025` of the sampled input it is **selected** (no new point;
  an explicit `output` moves it vertically). Otherwise a point is inserted (max **12** per channel,
  x kept within `0.025..=0.975`); its output defaults to the current curve value (identity on a
  flat curve), so picking never changes the look until you drag/set it.
- **GUI:** `◎` button on the TONE CURVE card (next to the point count) arms the picker for the
  active tab; click the photo, then drag the new point vertically in the curve. `Esc` cancels.
  Mutually exclusive with WB / Levels / Normalize / Color / Skin / Film Base pickers and crop.
- **CLI:** `dr curve pick <photo> --at x,y [--channel rgb|luma|r|g|b] [--output 0..1] [--force] [--agent]`
  (`x,y` are normalised cropped-output coordinates; default channel `luma`).
- **MCP:** `darkrune_edit_photo` `curve_pick: { "at": [x, y], "channel": "luma", "output": 0.6 }`
  (`at` required, strictly finite `0..=1`; unknown fields rejected; applied after `levels_pick`).
## PSD Export (2026-11 parity wave 3)

Capture One "Additional Export Formats" parity: flattened **Adobe Photoshop (`.psd`, v1)** output in 8-bit and 16-bit RGB, written by a dependency-free Rust encoder (`crates/decode/src/psd.rs`) behind the shared export path.

- **Formats:** `psd8` (8-bit, PackBits RLE `compression = 1` with per-row byte counts) and `psd16` (16-bit, raw big-endian `compression = 0`). Bare `psd` means `psd16`. JSON recipe specs serialize as `"format": "psd8"` / `"psd16"`.
- **Pixels:** identical to PNG8 / TIFF16 / PNG16 exports. They come from the same `render_export_quantized` path (crop, geometry, scaling, output sharpening, watermarks, output color space).
- **Structure:** a 3-channel RGB header, empty color-mode data, an image-resources section, an empty layer & mask section, then planar composite image data. The document has no layers.
- **Metadata:** the ICC output profile is image resource **1039**. It's added when `embed_icc` is `true` (the default) and kept even when `strip_metadata` is set. The source photo's XMP packet (IPTC, rating, label from its sidecar) is image resource **1060**. `strip_metadata: true` omits it.
- **Limits:** the canvas must be 1–30000 px on each edge. Larger outputs are rejected before rendering or touching disk, with a hint to export TIFF 16-bit instead.
- **Safety:** same atomic temp-dotfile + `sync_all` + `rename`, `guard_not_source`, RAW blocklist and `overwrite: false` defaults as every other format.

| Surface | How |
|---|---|
| GUI | Export view (`⌘⇧E`): each recipe row has a format chip that cycles JPEG → PNG 8 → PNG 16 → TIFF 16 → WebP → PSD 8 → PSD 16. Quick single-file export (`File ▸ Export…`) offers "16-bit Photoshop PSD". Contact sheets accept `.psd`. |
| CLI | `dr export shot.ARW -o out/shot.psd --to psd16` (or `--to psd8`). A `.psd` `-o` with `--to` left at its default infers `psd16`. An explicit non-PSD `--to` for a `.psd` file is a validation error. Multi-recipe (`--recipes` JSON) and `dr batch run` export targets accept `"format": "psd8"/"psd16"`. |
| MCP | `darkrune_cull_or_export` `{ "action": "export", "out": "…/x.psd", "format": "psd16" }`. A `.psd` `out` without `format` infers `psd16`. A mismatched `format` is rejected. `.psd` is in the allowed `out` extensions. `darkrune_preview_photo` refuses `.psd` (previews are JPEG). |

```bash
dr export shot.ARW -o retouch/shot.psd --to psd16 --color-space adobe-rgb   # 16-bit PSD + Adobe RGB ICC
dr export shot.ARW -o handoff/ --to psd8                                     # 8-bit RLE PSD into a folder
```

## Session Templates (2026-11 parity wave 4)

Capture One-style **Session Templates** (Session Builder): save the structure and defaults of an existing session as a named template, then create new sessions from it.

**Template model** (`crates/core/src/session_template.rs`, versioned JSON, `#[serde(default)]` everywhere):

| Field | Meaning |
|---|---|
| `folders.{capture,selects,output,trash}` | Names of the 4 standard folders (default `Capture`/`Selects`/`Output`/`Trash`) |
| `extra_folders` | Up to 16 extra subfolders — single path components only (no `/`, `\`, `:`, `..`, leading `.`/`~`, control chars; ≤ 64 chars; case-insensitively unique) |
| `default_style` | User Style / preset auto-applied by `dr session watch` when `--style` is omitted |
| `default_export_recipe`, `naming_template` | Default export recipe name and output naming template |
| `smart_albums` | Smart Album definitions seeded into the new session's `.darkrune-session.json` |
| `default_iptc` | IPTC fields (`creator`, `copyright`, `credit`, `usage_terms`, keywords, …) stamped by `dr session watch` hot-folder ingest (JSON `iptc_stamped`), **only filling empty fields** and merging keywords |

**Storage:** `~/.config/darkrune/session_templates/<slug>.json` (`$XDG_CONFIG_HOME` honored; `$DARKRUNE_SESSION_TEMPLATES_DIR` overrides). Names are slug-validated (`[a-z0-9_-]`, traversal rejected), writes are atomic (temp dotfile + `sync_all` + `rename`), reads are capped at 256 KiB, and saving an existing name is refused unless `--overwrite` / `overwrite: true`. A read-only built-in **`Default`** template matches plain `dr session init` and cannot be saved over or deleted.

**Creating a session never overwrites anything:** existing real folders are reused, a symlink or file in place of any session folder (or the root) is rejected before anything is created, and `.darkrune-session.json` (Smart Albums) / `.darkrune-session-template.json` (recorded defaults) are only written when absent (atomic no-clobber temp + `hard_link`). Originals are never touched.

**CLI:**

```bash
dr session template list                       # Default + saved templates
dr session template save ./Smith2026 --name "Wedding" \
    --style warm-film --export-recipe "Web 2048" --naming "{name}_{counter:4}" \
    --creator "Jane Doe" --copyright "© 2026 Jane Doe" --extra-folder Proofs [--overwrite]
dr session template show wedding
dr session template delete Wedding
dr session template schema
dr session init ./Jones2026 --template Wedding     # [--dry-run] prints the planned layout
dr session watch ./Jones2026/Capture --once        # uses the template's default style
```

`save` captures the folder names/defaults recorded in `.darkrune-session-template.json` (or the standard 4), every extra real non-hidden subfolder (max 16), and the session's Smart Albums; flags override/add.

**MCP** (`darkrune_manage_workflow`, per-action allow-listed arguments):

| Action | Arguments |
|---|---|
| `session_template_list` | — |
| `session_template_show` | `name` |
| `session_template_save` | `name`, `dir` (existing session), optional `description`, `default_style`, `default_export_recipe`, `naming_template`, `creator`, `copyright`, `extra_folders[]`, `overwrite` (default `false`) |
| `session_template_delete` | `name` |
| `session_init` + `template` | `dir`, `template` — `dir` follows the same rules as plain `session_init` (non-empty, no NUL, no `..`, not a symlink/file) |

```json
{ "action": "session_init", "dir": "/Users/me/Sessions/Jones2026", "template": "Wedding" }
```

Response includes `root`, `capture`/`selects`/`output`/`trash`, `extra_folders`, `created`, `existing`, `smart_albums_seeded`, `session_file_preserved`, `defaults_file_preserved`.

**GUI:** `File ▸ Session ▸ New Session from Template ▸ <template>…` picks a root folder, builds the session, opens its capture folder and starts the hot-folder watch. `File ▸ Session ▸ Save Session as Template` saves the open session (its root, resolving a `Capture/` folder to the parent) as a template named after the session folder. It never overwrites an existing template of the same name; use `dr session template save --overwrite` for that.

---

## Creativity-First Analog Studio, Creative Layer Stack & Repeatable Looks (`.drlook.json`)

Darkrune includes a first-class, GPU↔CPU-identical analog creative engine (`crates/core/src/{creative,creative_math,textures,knowledge,looks}.rs`), a 14-tile seamless built-in analog texture bank (+ 6 pure-procedural `proc:*` tiles + imported `user:*` PNGs), a shared **Analog Creative Knowledge Base** (20 film stocks, 12 paper substrates, 12 darkroom/optical processes, 15 coupled analog recipe rules), and repeatable **`.drlook.json` Looks** with deterministic per-photo seeding.

### 1. Creativity-First AI Agent Workflow (6 Steps)

1. **Analyze the Photo & Request Actionable Suggestions:**
   ```bash
   dr creative kb suggest photo.ARW
   # Or over MCP (omit `path` to analyze the live GUI canvas):
   # darkrune_creative_kb { "action": "suggest_for_photo", "path": "photo.ARW" }
   ```
   Inspect `analysis_summary` (tone key, dynamic range, clipping %, skin coverage %) and ranked `suggestions` — each suggestion includes an actionable `suggested_look_id`, optional guardrail-driven `creative_ops`, and optional gentle `recipe_patch` delta (covering all 14 built-in looks) alongside recommended film stock, paper substrate, and guardrails.

2. **Query the Analog Creative Knowledge Base & Single-Source Parameter Schema (Zero Guesswork):**
   Inspect exact per-kind bounds and all 17 blend modes via `dr fx schema`, `dr schema creative`, or MCP resource `darkrune://creative/schema`, and follow the coupled analog signal-chain rules:
   - **Stage 1 — Pre-Tonemap Linear HDR Optics:** `halation`, `bloom`, `lens_blur`, `chromatic_dispersion` run in linear HDR light BEFORE filmic tonemapping so only real speculars halo (and respect `blend_if_underlying`).
   - **Stage 2 — Underlying-Luminance `Blend-If` Tonal Headroom (`tonal_headroom`):** Lifts dead blacks (`0..71/255`) via Screen and pulls blown whites (`61..255/255`) via Linear Burn so downstream textures bite across the entire tonal range.
   - **Stage 3 — Dual-Scale Neutral-50% `Soft Light` Base (`base_substrate`):** Combines `base_organic_grain`, `base_halftone_screen`, and orthogonal paper tooth with zero exposure shift.
   - **Stage 4 — Multi-Angle Texture Interference & Special-8 Fill (`texture_stack`, `analog_grain`, `dust_and_scratches`, `light_leak`, `gradient_map`, `halftone`):**
     - Route `DarkBase` tiles (`grain_fine_35mm`, `grain_high_iso`, `grit_xerox_reticulation`, `fiber_brushed_horizontal`) to `screen_diff`; route `Midtone`/`BrightPaper` tiles (`paper_cotton_rag`, `paper_baryta_tooth`, `paper_mottled_pulp`) to `paper_burn` or `soft_weave`.
     - Modulate all 8 Adobe **Special-8** modes (`color_burn`, `linear_burn`, `color_dodge`, `linear_dodge`, `vivid_light`, `linear_light`, `hard_mix`, `difference`) via **`fill_opacity`** (scales the operand inside the nonlinear formula) instead of only `opacity`.
     - **`scale` is the apparent pattern size** on `texture_stack`, `base_substrate`, and `custom` passes (`0.25..=8.0`, default `1.0` = natural size): `2.0` doubles the pattern, `0.5` halves it. It is a fraction of the photo's short edge, so previews and exports of any size match. Edits, Styles, `.drlook.json` files and batch manifests with `schema_version` 1 stored the inverse and are converted when loaded, as are Looks and Styles without a version: always write `"schema_version": 2` in new ones.
     - Texture layers are tone-neutral: they add structure without shifting exposure, so do not compensate with `exposure`. Set `blend_mode` to replace the primary texture's blend in every built-in mode (`normal` keeps the mode's own); `color` is the one mode that recolours the photo.
   - **Stage 5 — Post-Texture Film LUT (`film_lut`):** Place `film_lut` AFTER `texture_stack` so `shadow_toe_crush` + `matte_white_cap` anchor and color-tint the lifted shadow texture fog inside the film curve.
   - **Final Layer — Physical Border (`border_frame`):** Always last so aspect-correct film rebates, Polaroid mounts, and deckled paper edges stay crisp.

3. **Compose a Custom Creative Layer Stack (`dr fx` / `darkrune_creative_stack`):**
   ```bash
   dr fx schema
   dr fx add photo.ARW --type halation --param amount=0.75 --param threshold=1.05
   dr fx add photo.ARW --type tonal_headroom --param shadow_lift=0.22 --param highlight_pull=0.16
   dr fx add photo.ARW --type texture_stack --texture paper_cotton_rag --blend hard-mix \
     --opacity 0.65 --fill 0.30 --blend-if 0.0,0.28,0.85,1.0 --param mode=paper_burn --param tint_strength=0.18
   dr fx update photo.ARW --index 2 --blend vivid-light --blend-if clear
   dr fx add photo.ARW --type film_lut --param profile_id=warm_portra --param shadow_toe_crush=0.05 --param matte_white_cap=0.95
   dr fx mask-add photo.ARW --index 2 --kind radial --op subtract --center 0.5,0.42 --radius 0.25,0.28 --feather 0.5
   dr fx reroll photo.ARW
   ```

4. **Render Visual Proof & Verify:**
   ```bash
   dr preview photo.ARW -o /tmp/creative-check.jpg --max-edge 1280
   # Or MCP: darkrune_preview_photo { "max_edge": 1024 }
   ```

5. **Save as a Repeatable `.drlook.json` Look (Built-In ID Collision Guard):**
   ```bash
   dr look save photo.ARW --name "Warm Cotton Editorial" \
     --description "Portra 400 with halation, cotton rag paper burn, and matte toe" \
     --tags editorial,portrait,warm --mood warm,soft --seed-policy per-photo
   # Pass `--auto-suffix` (or MCP `auto_suffix: true`) to auto-allocate a unique slug on built-in or existing ID collision.
   ```

6. **Batch Apply, Adjust Macros, Remix, or Randomize Across a Shoot (Canonical Filename Per-Photo Seeding):**
   Per-photo seeds hash the canonical lowercase filename (`photo_seed_key`), so relative paths, absolute paths, moved folders, GUI Studio, CLI, and MCP produce identical deterministic seeds. JSON inputs accept `u64` seeds/salts as integers OR decimal strings (preventing JS `>2^53` precision loss), and JSON responses emit `seed_str` / `look_seed_str` alongside `seed` / `look_seed`.
   ```bash
   # Preview resolved stack, canonical seed (+ seed_str), and user:* texture dependencies without writing sidecars:
   dr look apply warm_cotton_editorial ./shoot --picks --intensity 0.85 --per-photo-seed --salt 90071992547409931 --dry-run --json
   # Apply with locked seed OR deterministic per-photo seed (with optional --salt):
   dr look apply warm_cotton_editorial ./shoot --picks --intensity 0.85 --per-photo-seed
   dr look apply warm_cotton_editorial ./shoot/hero.ARW --seed 4242
   # Adjust Look macro sliders 1:1 with Studio UI (`look-intensity`, `texture`, `grain`, `matte`, `halation`, `border`, `color`):
   dr look macro ./shoot/hero.ARW --target grain --value 1.35
   dr look macro ./shoot/hero.ARW --target look-intensity --value 0.75
   dr look show ./shoot/hero.ARW   # Inspect active Look & live computed macro values on a photo
   dr look remix portra_400_cotton cinestill_800t_halation ./shoot/night01.ARW --weight 0.35 --save-as "Golden Neon"
   dr look randomize ./shoot/night01.ARW --scope subtle
   dr look export golden_neon -o ./deliverables/golden_neon.drlook.json   # Reports `user_texture_dependencies`
   ```
   And inside declarative `dr batch run <job.json>` manifests, use `apply_look` and `remix_look` operations (string `u64` seeds also accepted in JSON patches and batch jobs):
   ```json
   {
     "name": "Editorial Analog Look",
     "ops": [
       { "op": "apply_look", "id": "portra_400_cotton", "intensity": 0.88, "preserve_wb": true },
       { "op": "remix_look", "look_a": "portra_400_cotton", "look_b": "cinestill_800t_halation", "mix": 0.25, "intensity": 0.9 }
     ]
   }
   ```

### 2. CLI Command Reference (`dr creative`, `dr fx`, `dr look`)

| Command | Purpose & Flags |
|---|---|
| `dr creative kb list` | List Knowledge Base entries (`--category film\|paper\|process\|rule`, `--mood <tag>`) |
| `dr creative kb search <query>` | Substring search across stocks, substrates, processes, and coupled rules (`--category`, `--mood`) |
| `dr creative kb show <id>` | Full details for a single KB entry (e.g. `portra_400`, `cotton_rag_fine_art`, `special_eight_fill_vs_opacity`) |
| `dr creative kb suggest <photo>` | Run `analyze_linear_proxy` + `suggest_looks_for_analysis` for actionable photo-specific Looks (`suggested_look_id`, `creative_ops`, `recipe_patch`) & guardrails (`--proxy-edge`) |
| `dr creative textures list` | List 14 built-in seamless tiles, 6 `proc:*` tiles, and `user:*` PNGs (`--category paper\|fiber\|grain\|grit\|base\|procedural\|user`) |
| `dr creative textures show <id>` | Show texture descriptor (incl. `tile_span`: share of the short edge one tile covers at `scale` 1) and measured tile mean/std/dimensions |
| `dr creative textures import <file>` | Validate (max `8 MiB`, `2048×2048` PNG, normalized to the built-in tile size, R8) and import into `~/.config/darkrune/textures/` as `user:<slug>` (`--name <slug>`) |
| `dr fx schema` | Print authoritative single-source schema (`creative_kind_param_schema()`) for all 14 layer kinds, bounds/defaults, and all 17 blend modes (incl. Special-8 `vivid_light`, `linear_light`, `hard_mix`) |
| `dr fx list <photo>` | List ordered creative layers, stages, blend modes, `is_special_eight`, fill/opacity, masks, `look_seed`, and `look_seed_str` |
| `dr fx add <photo> --type <kind>` | Append/insert layer (`--name`, `--id`, `--blend` incl. `vivid-light`/`linear-light`/`hard-mix`, `--opacity`, `--fill`, `--blend-if b0,b1,w0,w1`, `--texture <id>`, `--seed <u64>`, `--index <i>`, repeatable `--param key=val`) |
| `dr fx update <photo> --index <i>` | Update layer properties (`--name`, `--blend`, `--opacity`, `--fill`, `--blend-if <range\|none\|clear\|null>`, `--texture`, `--seed`, `--enabled true\|false`, `--param key=val`) |
| `dr fx reorder <photo> --from <i> --to <j>` | Move a creative layer to a new stack position |
| `dr fx mask-add <photo> --index <i> --kind <k>` | Add `filled\|linear\|radial\|luma` mask (`--op add\|subtract\|intersect`, `--invert`, geometry/luma flags) |
| `dr fx reroll <photo>` | Deterministically reroll global `look_seed` (or layer seed with `--index <i>`, optional explicit `--seed <u64>`); emits `seed` + `seed_str` |
| `dr fx remove <photo> --index <i>` / `dr fx clear <photo>` | Remove one layer or clear the entire creative stack |
| `dr look list` | List 14 curated built-in Looks + user `.drlook.json` Looks (`--family`, `--mood`, `--builtin-only`, `--user-only`) |
| `dr look show <id_or_photo>` | Show full Look DNA, `recipe_patch`, `creative_layers`, `macros`, and `user_texture_dependencies` — or pass a photo path to inspect its active Look & live computed macro values |
| `dr look save <photo> --name <name>` | Extract creative grade + creative stack (preserving base develop / excluding geometry) to `~/.config/darkrune/looks/<slug>.drlook.json` (`--id`, `--description`, `--tags`, `--mood`, `--seed-policy locked\|per-photo`, `--seed`, `--auto-suffix`, `--overwrite`; rejects built-in ID collisions unless `--auto-suffix`) |
| `dr look apply <look_id> <paths...>` | Apply Look non-destructively over base develop (`--intensity 0..1`, `--seed <u64>` locked OR `--per-photo-seed [--salt <u64>]`, `--preserve-wb`, `--dry-run` returning resolved stack + `seed_str` + `user_texture_dependencies`, `--recursive`, `--picks`, `--min-rating`, `--agent`) |
| `dr look macro <photo>` | Adjust a Look macro 1:1 with Studio UI (`--target look-intensity\|texture\|grain\|matte\|halation\|border\|color`, `--value <f32>`, `--agent`, honors `--dry-run`) |
| `dr look remix <look_a> <look_b> [paths...]` | Blend two Looks cleanly (`--weight 0..1`, `--intensity`, `--seed <u64>` OR `--per-photo-seed [--salt <u64>]`, `--preserve-wb`, `--save-as <name>`, `--auto-suffix`, `--recursive`, `--picks`, `--min-rating`, `--agent`) |
| `dr look randomize <photo>` | Deterministic variation (`--scope seed\|subtle\|wild`, `--seed <u64>`, `--agent`); emits `seed` + `seed_str` |
| `dr look export <id> -o <file.drlook.json>` | Export portable `.drlook.json` (`--overwrite`, refuses RAW/source paths) and reports `user_texture_dependencies` |
| `dr look import <file.drlook.json>` | Validate (`.drlook.json`, `<= 1 MiB`) and import into user looks (`--name`, `--auto-suffix`, `--overwrite`; rejects built-in ID collisions unless `--auto-suffix`) |
| `dr look delete <id>` | Delete a saved user Look (refuses deleting built-in Looks) |

### 3. Local MCP (`2025-11-25`) Creative Resources & Tools

**4 Read-Only Creative MCP Resources (`resources/list` & `resources/read`):**
- `darkrune://creative/knowledge` — Complete Analog Creative Knowledge Base JSON (stocks, substrates, processes, coupled rules).
- `darkrune://creative/textures` — All built-in seamless tiles, pure-procedural `proc:*` tiles, and user `user:*` textures.
- `darkrune://creative/looks` — All 14 built-in Looks plus saved user `.drlook.json` Looks.
- `darkrune://creative/schema` — Single-source parameter schema (`creative_kind_param_schema()`) for all 14 `CreativeLayerKind` variants, parameter bounds/defaults, `blend_if_underlying`, and all 17 blend modes (including all 8 Special-8 fill-opacity modes).

**3 Creative MCP Tools + `darkrune_edit_photo` Integration:**
- **`darkrune_creative_kb`** (`read_only_hint: true`):
  - Actions: `search`, `list_stocks`, `list_papers`, `list_processes`, `list_rules`, `list_textures`, `get_entry`, `suggest_for_photo` (analyzes `path` or live GUI canvas when `path` is omitted and returns actionable `suggested_look_id`, `creative_ops`, and `recipe_patch`).
- **`darkrune_creative_stack`** (live GUI canvas sync + `⌘Z` undo + atomic sidecar preserving prior `revision`/`history`):
  - Actions: `list`, `add`, `update`, `remove`, `reorder`, `toggle`, `set_mask`, `reroll_seed`, `clear`.
  - Accepts `seed` as either JSON integer or decimal string (for `>2^53` JS precision), emits `seed_str` / `look_seed_str` in responses, clears `blend_if_underlying` when `null` is passed, and supports all 17 blend modes (including `vivid_light`, `linear_light`, `hard_mix`).
  - Strict validation: max `12` layers (`MAX_CREATIVE_LAYERS`), finite/range-checked parameters, validated `texture_id` and `blend_mode`, strict raw-key rejection on nested `layer` and `kind` objects.
- **`darkrune_looks`** (live GUI canvas sync + `⌘Z` undo + pinned `~/.config/darkrune/looks`):
  - Actions: `list`, `show` (by Look `id`, or omit `id` to inspect active Look & live macro values on target photo/live canvas), `save`, `apply`, `macro` (`target`: `look-intensity`/`texture`/`grain`/`matte`/`halation`/`border`/`color`, `value`), `remix`, `randomize`, `delete`, `export_look`, `import_look`.
  - Canonical seeding: uses `photo_seed_key` (including the live GUI open photo's path/name!) with `seed` (locked, integer or string) vs `per_photo_seed` + optional `salt` (integer or string), and emits `seed_str` / `look_seed_str` and `photo_seed_key`.
  - Strict security & portability: rejects built-in ID collisions on `save`/`remix`/`import_look` with `BUILTIN_ID_COLLISION` (unless `auto_suffix: true`), exposes `user_texture_dependencies` on `export_look` (and `show`/`save`/`apply`/`import_look`), never accepts untrusted base directory overrides, enforces traversal-safe slugs (`sanitize_look_slug`), `.drlook.json` extension, `1 MiB` (`MAX_LOOK_BYTES`) cap, `overwrite: false` default, and `guard_not_source`.
- **`darkrune_edit_photo`:**
  - Accepts optional `look: { "id": "portra_400_cotton", "intensity": 0.85, "seed": "42", "per_photo_seed": false, "salt": ..., "preserve_wb": false }` (canonical `photo_seed_key` including live GUI canvas path) alongside `patch` (which also accepts `creative_layers`, `creative_ops`, and `look_seed` as integer or string).
  - Strictly rejects unknown keys inside `patch.creative_layers` and `patch.creative_ops`, clears `blend_if_underlying` cleanly when `{"op": "update", "id": "...", "blend_if_underlying": null}` is passed, and emits `look_seed` + `look_seed_str` / `seed_str`.
