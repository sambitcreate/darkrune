---
name: darkrune-ui
description: >-
  Authoritative Darkrune UI/UX, typography, spacing, Rune component, Ambient Image Lighting
  (rune-light), accessibility, and visual verification rules. Activate whenever building,
  editing, restyling, or reviewing any UI, side panel, toolbar, popover, Settings view,
  slider, button, card, theme, or compositor code in Darkrune (crates/app).
---

# Darkrune UI Design System & Engineering Rules

Follow these rules whenever adding, modifying, or reviewing UI in `crates/app`. Every invariant below is backed by Darkrune's design system, Rune's renderer, and automated CI guardrails.

---

## 1. Visual Language & Surface Discipline

- **Dual Theme Fidelity:**
  - **Light Mode:** Warm neutral gallery canvas (`#F0F1F3`), airy chrome (`#F7F7F8`), pure white floating squircle cards (`#FFFFFF`), soft recessed controls (`#F3F3F5`), soft charcoal active switch (`#3F4147` in Graphite). Keep Light Mode ambient lighting bright (`ambient >= 0.93`) and contact AO airy (`<= 0.06` in `Soft`).
  - **Dark Mode:** Deep neutral obsidian canvas (`#0D0E10`), chrome (`#131417`), elevated cards (`#191B1F`), recessed controls (`#121316`).
- **Concentric Continuous Corners Everywhere:**
  - ALWAYS use `theme.card_radius`, `theme.control_radius`, `theme.pill_radius`, or `theme.thumb_radius` paired with `.continuous_corners()`.
  - **NEVER** use legacy `k.radius.*` or hardcoded numeric `.radius(8.0)` literals (except `radius::circle(d)` for true circles/pills).
- **Zero Box-in-Box Border Noise:**
  - In `CardSurface::Shadow` mode, let surface contrast and subtle elevation carry hierarchy — do NOT stack visible `.border(...)` hairlines on top of `card_shadows` / `pill_shadows` / `inset_shadows`.
  - Use `0.5pt` `studio_hairline(theme)` dividers to separate rows inside a single card rather than nesting bordered sub-boxes.
  - Pair `.radius(r).continuous_corners()` with `.clip_rounded(r)` on recessed containers that host edge-to-edge hover rows (like `soft_recessed_surface`) so hovered first/last rows never bleed square corners.
- **Layout Rhythm & macOS HIG Clearance:**
  - Preserve `INSPECTOR_W = 388.0`, `space::PANEL_PAD = 12.0`, `space::CARD_PAD = 16.0` (`CARD_INNER_W = 332.0`), `space::SETTINGS_CARD_PAD = 18.0`, `VERTICAL_RAIL_W = 54.0`, and `TITLEBAR_H = 50.0`.
  - Always respect `insets.leading + space::XXL` on the titlebar so macOS traffic lights maintain **`0 overlapping elements`**.

---

## 2. Typography, Case, Optical Kerning & Numerals (`crate::tokens::ty`)

- **Zero inline `TextStyle` literals outside `crates/app/src/tokens.rs`.** Always use or extend `tokens::ty::*`.
- **Calm Title-Case Hierarchy — NEVER Shouty Tracked ALL-CAPS:**
  - Card & section headers (`Histogram`, `Base Characteristics`, `White Balance`, `Exposure & Tone`, `Theme Mode`, `Style Lab`): **Title Case** with `ty::section_header(k)` (`13.0/18.0 w600 -0.14pt`) in primary `theme.ink`.
  - Quiet sidebar / sub-group headers (`Studio`, `Agents & System`, `Mask Tools`, `Diagnostics`): **Title Case** with `ty::group_label(k)` (`11.5/16.0 w560 -0.02pt`) in `theme.ink_faint`.
  - Settings page H1: `ty::page_title(k)` (`20.0/26.0 w620 -0.38pt`) + `ty::dialog_body(k)` subtitle.
  - Buttons, pills & tabs: `ty::button_compact(k)` / `ty::button_compact_rest(k)` or `ty::control_label_medium(k)` / `ty::control_label(k)` — **NEVER** `ty::section_header(k)`.
- **Tabular Inter for UI Readouts; `IBM Plex Mono` Strictly for Code:**
  - Numeric readouts (`+0.35 EV`, `6755 K`, `100%`, `BLK 0.0%`, `Y -0.04`) use `ty::mono_value` / `ty::mono_compact` / `ty::mono_micro` (bundled `InterVariable.ttf` with `'tnum' 1, 'cv05' 1, 'case' 1` — zero 120Hz scrub jitter).
  - Reserve `ty::code_block(k)` and `ty::code_inline(k)` (`Family::Mono`) strictly for JSON, CLI commands (`dr …`), MCP tool names/URLs, and file paths. **NEVER** use monospace on prose labels, filter chips, look subtitles, or table headers.

---

## 3. Component Primitives (`crate::ui::*`) — Zero Raw `rune_kit` Drift

- Always use Darkrune's pre-marked `Studio*` primitives rather than raw `rune_kit::{Button, IconButton, Switch, TextInput, Checkbox}`:
  - **Cards & Dividers:** `studio_card`, `studio_card_padded`, `collapsible_studio_card`, `studio_disclosure_row`, `studio_hairline`, `studio_v_divider`.
  - **Controls:** `StudioButton`, `StudioIconButton`, `StudioSwitch` (with `.compact(true)` for dense rows and `.passive(true)` when visually embedded inside a clickable menu row), `StudioSegmented` (with `.as_tablist()` for tab bars and `.disabled(bool)` when inactive), `StudioSlider`, `SpectralSlider`, `EyeOpacitySlider`, `StudioBadge`, `StudioKeycap`, `HoverActionRow`.
- **Text Inputs (`studio_text_field` / `studio_text_field_compact`):**
  - Always wrap `rune::text_input` inside `studio_text_field` / `studio_text_field_compact` (which sets `.role("textbox")` so Rune routes clicks on outer padding and leading icons into focus, I-beam cursor, and right-click field menus).
  - Register every new `TextEdit` in **both** `AppState::any_text_input_focused()` (suppresses bare-key darkroom shortcuts while typing) **and** `AppState::blur_all_text_inputs()` (so `Key::Escape` blurs the focused field before dismissing Settings/Export/overlays).
- **Popovers & Progressive Disclosure:**
  - Never stack unlabeled segmented controls — every control needs a crisp Title-Case label.
  - Group long menus into logical sections or a 2-tab `StudioSegmented::as_tablist()`, and progressively disclose dependent sub-controls (e.g., `Proof Space` + `Gamut Warning` only when `Soft Proof` is on).
  - When a control is unavailable (e.g., `Ambient Shadows` while `Photo Light == Off`), disable it properly via `.disabled(true)` (never just `.opacity(0.48)` leaving it clickable/focusable!).

---

## 4. Ambient Image Lighting (`rune-light`) & Decoupled Shadows

Because `El::mark(u32)` inherits to unmarked children and `instance_to_prim` culls nested `MARK_CARD` rects inside their parent card, **an unmarked filled control inside a card renders completely flat (unlit)**.

- **Required Mark Taxonomy (`crate::ui::lighting::*`):**
  - `MARK_CARD` — top-level floating cards (`studio_card`, `collapsible_section_card`).
  - `MARK_CONTROL` — interactive rest controls inside cards/chrome (sliders, switches, segmented tracks, buttons, dropdowns, disclosure rows, text inputs, badges, `ⓘ` info badges).
  - `MARK_PILL` — elevated/active controls sitting proud of cards or tracks (primary CTAs, active radio/preset pills, slider thumbs, switch thumbs, segmented active thumbs, toolbar pills).
  - `MARK_RAIL_TILE` / `MARK_THUMB` — vertical icon rail tiles and filmstrip/grid photo cards.
  - `MARK_OVERLAY` — floating popovers, modals, command palette, toasts.
  - `MARK_FLAT` — non-interactive inner fills, slider progress bars, zero/detent ticks, color dots, hairlines, decorative icon chips, and recessed sub-panel containers that host lit controls inside them.
- **Avoid Text-in-Layer Darkening:**
  - Never put `.clip_rounded(r)` directly on a container that also wraps text glyphs (such as capsule slider labels/values) — that opens a `Kind::Layer` and routes glyphs through `base_raw` instead of `text_ui` (`TextPolicy` + `TextLinearizePipeline`). Instead, put `.clip_rounded(r)` on a pinned `MARK_FLAT` inner fill/tick container *behind* the text row.
- **Gradient Tracks:**
  - Gradient-only slider bars (`SpectralSlider`) MUST carry a solid base `.fill(...)` underneath `.linear_gradient(...)` so `rune-light` extracts one clean rounded-rect primitive.
- **Zero Double-Shadowing:**
  - `AmbientShadowMode` (`Off | Soft | Deep`) is decoupled from `AmbientLightingMode`. Use `theme.apply_card_surface(...)` and `theme.active_pill_shadows()` (precomputed `card_rim_shadows` / `pill_rim_shadows`, zero per-frame `Vec` allocation) so baked drop shadows never stack onto live `rune-light` cast shadows and `Shadows: Off` never looks darker than `Shadows: Soft`.

---

## 5. Accessibility, Contrast, Focus & State Hygiene

- **WCAG AA (`>= 4.5:1`)** across all Light & Dark theme × Accent combinations (enforced by `ui::theme::tests::all_theme_combinations_resolve_with_crisp_contrast_and_radii`).
- **No Nested Focusable Controls:**
  - Never nest a focusable button or live `StudioSwitch` inside another focusable button/row. Use `.passive(true)` for visual-only switches inside clickable `menuitemcheckbox` rows, and place floating card actions (like `btn-look-remix` or layer visibility chips) as siblings of the main selection button.
- **Complete Keyboard & ARIA Coverage:**
  - Every clickable row, chip, color tag, and rating star MUST carry `.role(...)`, `.label(...)`, and `.focusable(true)`.
  - Wrap `role("radio")` groups in `.role("radiogroup").label(...)` and tab bars in `.as_tablist()`.
  - Never leave dead click zones inside hoverable rows (make the selection handler cover the full non-action row area).
- **Region Caching & Popover Hygiene:**
  - Hash any new UI visibility/mode field into the appropriate `*_region_key` / `menu_state_hash` in `state.rs` / `state_settings.rs`.
  - Dismiss transient popovers (`self.overlays_popover_open = false`) on view transitions (`toggle_grid_browser_tx`, `set_show_settings_tx`, `set_show_export_tx`, `open_command_palette`).
  - Preserve existing `.key(...)` strings whenever refactoring existing UI so layout/interaction tests never break.

---

## 6. Mandatory Verification Checklist (`--release`-only)

Never create `target/debug` locally when `target/release` is active (per `AGENTS.md`). Before finishing any UI change:

1. **Format, lint & full test suite:**
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets --release -- -D warnings
   cargo test --workspace --release
   ```
   Confirm all UI guardrails pass:
   - `ui::lighting::tests::all_inspector_tabs_interactive_controls_emit_light_prims` (audits all 8 tabs × Dark & Light × `Capsule`/`Paddle`/`ThinRing`)
   - `ui::theme::tests::all_theme_combinations_resolve_with_crisp_contrast_and_radii`
   - `ui::theme::tests::typography_scale_optical_tracking_and_tabular_numerals_are_consistent`
   - `studio_layout_tests::*` & `workspace_tests::*`
2. **Visual GPU verification (`--chrome --snap`):**
   Render full-window snapshots to `/tmp`, inspect them with `read_file` for typography, spacing, contrast, continuous corners, ambient lighting catch-lights, and `0 overlapping elements` on macOS traffic lights, then delete the temporary PNGs:
   ```bash
   cargo build --release --bin darkrune
   for scene in default ambient-studio ambient-light-mode color tone-curve soft-proof settings-appearance-light; do
     ./target/release/darkrune --chrome --scene "$scene" --snap "/tmp/dr-ui-${scene}.png"
   done
   # inspect with read_file, then clean up:
   rm -f /tmp/dr-ui-*.png
   ```
3. **Keep README screenshots in sync (enforced by `.githooks/pre-commit`):**
   - Run `./scripts/update_readme_screenshots.sh --check` (or `./scripts/update_readme_screenshots.sh` to regenerate all 6 `docs/assets/darkroom-*.png` scenes) and commit updated `docs/assets/darkroom-*.png` alongside any UI changes that visually affect them.
   - Ensure the repo hook is installed (`./scripts/install_hooks.sh` -> `core.hooksPath = .githooks`).
   - Also keep Light Mode's default `CanvasMat::MatchUi` matching the active theme (`#F0F1F3` in Light, `#0D0E10` in Dark).
