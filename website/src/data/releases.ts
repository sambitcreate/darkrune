import rawGenerated from "./releases.generated.json";

export interface ReleaseAsset {
  name: string;
  url: string;
  sizeBytes: number;
  sha256: string | null;
}

export interface RawRelease {
  tag: string;
  version: string;
  name: string;
  publishedAt: string;
  prerelease: boolean;
  htmlUrl: string;
  body: string;
  assets: {
    dmg: ReleaseAsset | null;
    zip: ReleaseAsset | null;
    tarball: ReleaseAsset | null;
    checksumsUrl: string | null;
  };
}

export interface ReleaseEntry extends RawRelease {
  title: string;
  summary: string;
  bullets: string[];
  dateFormatted: string;
}

const CURATED: Record<string, { title: string; summary: string; bullets: string[] }> = {
  "v0.6.0": {
    title: "Rebuilt textures & effects, near-zero idle power",
    summary: "Sharper film and paper textures, effects that match between preview and export, and no GPU use at rest.",
    bullets: [
      "Redrew all 20 built-in textures at 1024 px and made them tone-neutral, so they add texture without washing out the photo.",
      "Texture Scale now works the way it reads (bigger is bigger), and patterns look the same at every export size. Existing edits are converted when opened.",
      "Rebuilt halation, bloom, lens blur, film grain, dust, light leaks, halftone, and borders.",
      "Fixed over-sharpened small exports.",
      "Darkrune no longer uses the GPU while idle, and moving the pointer over a photo costs far less.",
      "Updated to the latest Rune.",
    ],
  },
  "v0.5.1": {
    title: "Live Dock icon fix & Settings shortcut",
    summary: "Quick polish release for v0.5's icon studio and titlebar navigation.",
    bullets: [
      "Clicking the Darkrune titlebar button now toggles Settings (⌘,) directly.",
      "Fixed live macOS Dock icon switching so all 7 V11 icons update immediately at Retina resolution.",
    ],
  },
  "v0.5.0": {
    title: "Studio UI overhaul, magnetic zoom & 7 V11 icons",
    summary: "Calmer typography, decoupled Ambient Image Lighting shadows, and live macOS Dock icons.",
    bullets: [
      "Redesigned inspector typography, spacing, and visual hierarchy across all 8 tabs, Settings, and filmstrip.",
      "Decoupled Ambient Image Lighting (rune-light) shadows so interactive cards stay crisp.",
      "Added cursor-anchored magnetic zoom (100% / 150% / 200% detents) and theme-matched photo mat.",
      "Shipped 7 grainy V11 studio app icons with a live macOS Dock switcher.",
    ],
  },
  "v0.4.0": {
    title: "Sparkle 2 auto-updates & Homebrew cask",
    summary: "Automatic EdDSA-signed in-app updates and streamlined macOS installs.",
    bullets: [
      "Added Sparkle 2 automatic updates via GitHub Pages appcast (opt-out with DARKRUNE_DISABLE_UPDATER=1).",
      "Published official Homebrew cask installing Darkrune.app alongside the dr CLI.",
      "Moved PR verification to fast Linux CI.",
    ],
  },
  "v0.3.0": {
    title: "Introducing Darkrune",
    summary: "Official rebrand from Rune Darkroom to Darkrune across app, CLI, sidecars, and MCP.",
    bullets: [
      "Renamed the application bundle to Darkrune.app (com.sambitcreate.darkrune).",
      "Unified the CLI as dr, sidecars as .darkrune-edit.json, Looks as .drlook.json, and MCP tools under darkrune_*.",
    ],
  },
  "v0.2.1": {
    title: "Signed & Apple-notarized macOS DMG",
    summary: "First Developer ID–signed and notarized release for Apple Silicon.",
    bullets: [
      "Shipped signed and Apple-notarized macOS 14+ ARM64 DMG installer.",
      "Fixed DMG volume padding on macOS 15.",
    ],
  },
  "v0.2.0": {
    title: "Initial public release & Analog Darkroom Studio",
    summary: "16-bit linear Rust + Metal develop engine, 16 AI layers, and 14 Analog Looks.",
    bullets: [
      "Single-pass Rgba16Float Metal develop pipeline running at 120Hz with < 2e-3 GPU↔CPU export parity.",
      "16 adjustment layers with Apple Vision ANE + SAM 2.1/3 AI masking, 14 camera profiles, and .dcp/.icc/.cube/.costyle import.",
      "Creativity-first Analog Studio with 14 repeatable Looks, 14 creative layer kinds, and 17 blend modes.",
      "7-format rayon-parallel export (JPEG, PNG 8/16, TIFF-16, WebP, PSD 8/16) with embedded ICC & XMP.",
    ],
  },
};

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return "";
  return `${(bytes / (1000 * 1000)).toFixed(1)} MB`;
}

const DATE_FORMATTER = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
  year: "numeric",
  timeZone: "UTC",
});

export function formatDate(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return DATE_FORMATTER.format(d);
}

const dataset = rawGenerated as {
  repo: string;
  latestStableTag: string;
  releases: RawRelease[];
};

export const REPO_URL = `https://github.com/${dataset.repo}`;
export const APPCAST_URL = "https://sambitcreate.github.io/darkrune/appcast.xml";

export const RELEASES: ReleaseEntry[] = dataset.releases.map((r) => {
  const c = CURATED[r.tag];
  return {
    ...r,
    title: c?.title ?? r.name,
    summary: c?.summary ?? "",
    bullets: c?.bullets ?? [],
    dateFormatted: formatDate(r.publishedAt),
  };
});

export const LATEST_RELEASE =
  RELEASES.find((r) => r.tag === dataset.latestStableTag) ?? RELEASES[0];
