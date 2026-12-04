import appFacts from "./app-facts.json";
import { LATEST_RELEASE, formatBytes } from "./releases";

export type CompareCat = "speed" | "color" | "workflow" | "pricing";

export interface CompareRow {
  id: string;
  cat: CompareCat;
  dimension: string;
  darkrune: string;
  captureOne: string;
  lightroom: string;
  badge?: "edge" | "roadmap";
}

/**
 * ISO date (YYYY-MM-DD) of the last vendor pricing check.
 * Empty until Sambit re-verifies Capture One and Adobe public plans.
 * verify-seo requires this export and a visible "Last checked" line.
 */
export const COMPARISON_LAST_CHECKED = "";

const dmgLabel = formatBytes(LATEST_RELEASE.assets.dmg?.sizeBytes ?? 0);
const dmgPhrase = dmgLabel ? `${dmgLabel} signed DMG` : "signed DMG";

export const COMPARE_TABS: { id: "all" | CompareCat; label: string }[] = [
  { id: "all", label: "All" },
  { id: "speed", label: "Speed & Engine" },
  { id: "color", label: "Color & Analog" },
  { id: "workflow", label: "Workflow & AI" },
  { id: "pricing", label: "Pricing & Agents" },
];

export const COMPARE_ROWS: CompareRow[] = [
  {
    id: "price",
    cat: "pricing",
    dimension: "Pricing",
    darkrune: "Free & open source (MIT). $0 forever.",
    captureOne: "~$18/mo annual, $28/mo monthly, or $349 single-version perpetual.",
    lightroom: "Subscription only: ~$11.99/mo (1 TB) or ~$19.99/mo with Photoshop.",
    badge: "edge",
  },
  {
    id: "offline",
    cat: "pricing",
    dimension: "Accounts & offline",
    darkrune: "100% local. No account, no telemetry, no background daemon.*",
    captureOne: "Account required; 30-day online check-in on subscriptions.",
    lightroom: "Adobe ID + Creative Cloud daemon; 30–99 day offline lockout.",
    badge: "edge",
  },
  {
    id: "footprint",
    cat: "speed",
    dimension: "Engine & size",
    darkrune: `Native Rust + Metal GPU (120Hz, Rgba16Float). ${dmgPhrase}.`,
    captureOne: "C++/Metal desktop app (~2–2.5 GB installer).",
    lightroom: "C++/Lua desktop + cloud app (~2–3 GB + CC daemon).",
    badge: "edge",
  },
  {
    id: "parity",
    cat: "speed",
    dimension: "GPU ↔ export parity",
    darkrune: "CI-verified < 2e-3 sRGB match between Metal viewport and rayon export.",
    captureOne: "Proprietary 16-bit engine with mature ICC pipeline.",
    lightroom: "16-bit Camera Raw / ProPhoto RGB pipeline.",
  },
  {
    id: "storage",
    cat: "workflow",
    dimension: "Files & sidecars",
    darkrune: "Open any folder immediately. Atomic .darkrune-edit.json + opt-in XMP.",
    captureOne: "4-folder Sessions (.cos sidecars) or SQLite Catalogs.",
    lightroom: "Mandatory SQLite catalog in Classic; cloud-centric in CC.",
    badge: "edge",
  },
  {
    id: "color",
    cat: "color",
    dimension: "Color grading",
    darkrune: "3-Way & Master wheels, Fritsch-Carlson curves, Levels, 8-band HSL, Skin Tone Uniformity, .costyle/.dcp/.cube import.",
    captureOne: "Industry benchmark color wheels, unlimited Advanced Color slices, ProStandard profiles.",
    lightroom: "3-Way Color Grading, Point Color, Calibration, broad ACR camera profiles.",
  },
  {
    id: "analog",
    cat: "color",
    dimension: "Analog & film looks",
    darkrune: `Built-in Analog Studio: ${appFacts.builtinLooksCount} Looks, 14 creative layers (Halation, Bloom, Substrates, Borders), 17 blend modes.`,
    captureOne: "Styles & 6 grain profiles; no native halation or paper substrate stack.",
    lightroom: "Presets & grain; complex film optics/textures require Photoshop.",
    badge: "edge",
  },
  {
    id: "masking",
    cat: "workflow",
    dimension: "Layers & AI masking",
    darkrune: "16 layers, Combine Masks, Magic Brush, on-device Apple Vision ANE + SAM 2.1/3, Auto Dust.",
    captureOne: "16 layers, People 9-part retouch, AI Subject/Select, AI Denoise.",
    lightroom: "Unlimited AI masks, AI Denoise, Generative Remove, HDR & Pano merge.",
  },
  {
    id: "export",
    cat: "speed",
    dimension: "Export formats",
    darkrune: "JPEG, PNG 8/16, TIFF-16, WebP, PSD 8/16 with embedded sRGB / P3 / Adobe RGB ICC & XMP.",
    captureOne: "JPEG, TIFF, PNG, PSD, DNG, EIP (no native WebP/AVIF).",
    lightroom: "JPEG, TIFF, PSD, DNG, AVIF, JXL with native HDR Gain Maps.",
  },
  {
    id: "agents",
    cat: "pricing",
    dimension: "CLI & AI agents",
    darkrune: `Native 1:1 parity: dr CLI (${appFacts.cliCommandCount} commands) + built-in Local MCP (${appFacts.mcpTools.length} tools) with live ⌘Z GUI bridge.`,
    captureOne: "macOS AppleScript / JXA dictionary; no CLI or MCP.",
    lightroom: "Lua plugin SDK; no CLI or official MCP.",
    badge: "edge",
  },
  {
    id: "roadmap",
    cat: "workflow",
    dimension: "Current gaps",
    darkrune: "Hot Folder ingest shipped; direct USB/Wi-Fi tethering, HDR/Pano merge & Windows/Linux installers on roadmap.",
    captureOne: "Industry leader in wired/wireless studio tethering & Capture One Live.",
    lightroom: "Mature HDR/Pano merge, cloud sync & cross-platform installers.",
    badge: "roadmap",
  },
];
