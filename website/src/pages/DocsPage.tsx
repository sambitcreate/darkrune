import { Link } from "react-router-dom";
import { DownloadLink } from "../components/DownloadLink";
import { InstallBlock } from "../components/InstallBlock";
import appFacts from "../data/app-facts.json";

const SECTIONS = [
  { id: "getting-started", label: "Getting Started" },
  { id: "color-and-tone", label: "Color & RAW Editing" },
  { id: "analog-studio", label: "Analog & Design Studio" },
  { id: "layers-and-masks", label: "Layers & AI Masks" },
  { id: "workflow-and-export", label: "Folders & Exporting" },
  { id: "workspace", label: "Workspace & Icons" },
  { id: "ai-agents", label: "AI Agents & CLI" },
];

export function DocsPage() {
  return (
    <div className="wrap">
      <section className="page-header">
        <div className="page-kicker">Guide</div>
        <h1>How Darkrune works</h1>
        <p>
          Everything you can make with Darkrune, from crisp portrait color grading to tactile film
          looks, paper textures, and print-ready exports, explained in plain English.
        </p>
      </section>

      <div className="docs-layout">
        <aside className="docs-sidebar" aria-label="Guide sections">
          <nav>
            <ul>
              {SECTIONS.map((s) => (
                <li key={s.id}>
                  <a href={`#${s.id}`}>{s.label}</a>
                </li>
              ))}
            </ul>
          </nav>
        </aside>

        <div className="docs-body">
          <section id="getting-started" className="docs-section">
            <h2>Getting started</h2>
            <p>
              Darkrune is built to stay out of your way. Install the Mac app, then open any folder
              of photos or graphics. There is no account setup, no cloud upload, and no slow catalog
              import.
            </p>
            <InstallBlock heading="h3" />
            <p>
              Every edit you make is completely non-destructive. Your original RAW, JPEG, PNG, or
              TIFF files are never modified. Darkrune saves your recipe cleanly alongside each
              image so your projects stay portable and easy to back up anywhere.
            </p>
            <div className="docs-chips">
              <span>Apple Silicon (macOS {appFacts.minMacOS})</span>
              <span>RAW, ProRAW, HEIC, JPEG, PNG, TIFF &amp; WebP</span>
              <span>Automatic in-app updates via Sparkle</span>
            </div>
          </section>

          <section id="color-and-tone" className="docs-section">
            <h2>Color &amp; RAW editing</h2>
            <p>
              Whether you are balancing natural skin tones for a portrait shoot or pushing bold
              editorial contrast, Darkrune gives you tactile, studio-grade color tools rendered in
              rich 16-bit color:
            </p>
            <ul>
              <li>
                <strong>Exposure &amp; Tone:</strong> Exposure, Contrast, Highlights, Shadows,
                Whites, Blacks, RAW Highlight Recovery, and live clipping overlays.
              </li>
              <li>
                <strong>3-Way Color Balance &amp; Curves:</strong> Independent Shadows, Midtones,
                Highlights, and Master wheels alongside smooth RGB, Luma, and per-channel Tone
                Curves and Levels.
              </li>
              <li>
                <strong>Targeted Color &amp; Skin Tones:</strong> 8-band Color Editor, 4-slice
                Advanced Color targeting, Capture One-style Skin Tone Uniformity, Normalize, and
                Smart Adjustments to match a whole shoot to one hero frame.
              </li>
              <li>
                <strong>Camera Profiles &amp; Film Negatives:</strong> {appFacts.cameraProfilesCount}{" "}
                built-in camera &amp; film simulation profiles, full <code>.dcp</code> /{" "}
                <code>.icc</code> / <code>.cube</code> LUT import, and a dedicated Film Negative
                conversion mode for scanned film.
              </li>
            </ul>
          </section>

          <section id="analog-studio" className="docs-section">
            <h2>Analog looks &amp; graphic design studio</h2>
            <p>
              Built equally for graphic designers, art directors, and film lovers. Instead of
              bouncing between three apps to add texture and atmosphere to a poster, album cover, or
              editorial layout, Darkrune includes a dedicated Analog Studio right inside the
              darkroom:
            </p>
            <ul>
              <li>
                <strong>{appFacts.builtinLooksCount} Crafted Looks:</strong> Instant starting points
                including <em>Portra 400 Cotton Print</em>, <em>CineStill 800T Halation</em>,{" "}
                <em>Tri-X Xerox Zine</em>, <em>Risograph 2-Ink Print</em>,{" "}
                <em>Prussian Blue Cyanotype</em>, and <em>Polaroid SX-70 Instant</em>, each with
                simple macro dials for intensity, texture, grain, halation, and borders.
              </li>
              <li>
                <strong>14 Creative Layer Types:</strong> Stack optical Halation, soft Bloom,
                Chromatic Dispersion, real Paper Substrates, seamless Analog Grain, Dust &amp;
                Scratches, Light Leaks, Halftone screens, Gradient Maps, and print Border Frames.
              </li>
              <li>
                <strong>17 Photoshop-Style Blend Modes:</strong> Includes Special-8 fill opacity
                modes and Blend-If luminance protection so textures and grain sit naturally in
                midtones without muddying deep shadows or highlights.
              </li>
              <li>
                <strong>Repeatable Project Looks:</strong> Save any combination as a shareable{" "}
                <code>.drlook</code> file so every visual in a campaign, zine, or lookbook shares
                one cohesive signature.
              </li>
            </ul>
          </section>

          <section id="layers-and-masks" className="docs-section">
            <h2>Layers, AI masks &amp; retouching</h2>
            <p>
              Shape light selectively without leaving the app. Darkrune supports up to{" "}
              <strong>16 non-destructive adjustment layers</strong> per image:
            </p>
            <ul>
              <li>
                <strong>On-Device AI Masking:</strong> One-click AI Subject, AI Background, and
                interactive point-or-box AI Select powered privately on your Mac via Apple Vision
                and optional SAM 2.1 / SAM 3 models.
              </li>
              <li>
                <strong>Precision Mask Tools:</strong> Linear &amp; Radial gradients, Luminance
                Range masks, Magic Brush, edge-aware Auto Mask, Refine Mask, and Add / Subtract /
                Intersect mask combining.
              </li>
              <li>
                <strong>Clean Retouching:</strong> Non-destructive Spot Heal and Clone stamps plus
                one-click Auto Dust Removal you can copy across an entire shoot.
              </li>
            </ul>
          </section>

          <section id="workflow-and-export" className="docs-section">
            <h2>Folders, culling &amp; exporting</h2>
            <p>
              Work straight from any folder on your Mac or external SSD, or spin up structured
              4-folder Sessions (Capture, Selects, Output, Trash) for client work.
            </p>
            <ul>
              <li>
                <strong>Fast Review &amp; Culling:</strong> Collapsible filmstrip, grid browser,
                0–5 star ratings, Picks &amp; Rejects, 7 color tags, Virtual Variants, Similar-Shot
                grouping, and AI Review to flag soft focus or closed eyes automatically.
              </li>
              <li>
                <strong>Bring Your Existing Styles:</strong> Import Capture One{" "}
                <code>.costyle</code> and <code>.costylepack</code> files directly, copy selective
                adjustments across frames, and organize with Smart Albums and IPTC keywords.
              </li>
              <li>
                <strong>Ready for Print, Web, or Photoshop:</strong> Export in parallel to{" "}
                <strong>JPEG, 8/16-bit PNG, 16-bit TIFF, WebP, and 8/16-bit PSD</strong> with
                embedded sRGB, Display P3, or Adobe RGB color profiles, output sharpening,
                watermarks, contact sheets, and Soft Proofing.
              </li>
            </ul>
          </section>

          <section id="workspace" className="docs-section">
            <h2>Workspace &amp; customization</h2>
            <p>
              Darkrune is designed to feel calm and color-accurate while letting you tailor the
              studio to your taste:
            </p>
            <ul>
              <li>
                <strong>Ambient Image Lighting:</strong> Your active photo gently illuminates the
                surrounding studio controls with real-time ambient glow (adjustable from Off to
                Studio).
              </li>
              <li>
                <strong>Light &amp; Dark Modes:</strong> Flip seamlessly with <code>⌘⇧L</code>, with
                theme-matched canvas mats and cursor-anchored magnetic zoom.
              </li>
              <li>
                <strong>{appFacts.dockIcons.length} Live macOS Dock Icons:</strong> Pick from{" "}
                {appFacts.dockIcons.length} grainy studio color palettes in Settings (<code>⌘,</code>
                ). Your Dock icon updates immediately without restarting.
              </li>
            </ul>
          </section>

          <section id="ai-agents" className="docs-section">
            <h2>AI agents &amp; automation</h2>
            <p>
              Want an AI assistant to help cull a shoot, match exposure across 40 portraits, apply
              an analog look across a design folder, or export three deliverables at once? Darkrune
              speaks native MCP and includes the <code>dr</code> command-line tool, so you can
              connect it to Claude, Cursor, Antigravity, Windsurf, or any MCP-compatible agent.
            </p>
            <div className="hero-actions">
              <Link to="/agents" className="pill pill-primary">
                Connect an agent →
              </Link>
              <DownloadLink href="/download/macos" className="pill pill-secondary">
                Download for macOS ↓
              </DownloadLink>
            </div>
          </section>
        </div>
      </div>

      <div className="section-block" />
    </div>
  );
}
