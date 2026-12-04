import { useState } from "react";
import { Link } from "react-router-dom";
import shotColor from "../assets/generated/darkroom/darkroom-color.webp";
import shotDefault from "../assets/generated/darkroom/darkroom-default.webp";
import shotFilmstrip from "../assets/generated/darkroom/darkroom-filmstrip.webp";
import shotLight from "../assets/generated/darkroom/darkroom-light.webp";
import { DownloadLink } from "../components/DownloadLink";
import { InstallBlock } from "../components/InstallBlock";
import appFacts from "../data/app-facts.json";
import { STUDIO_ICONS } from "../data/icons";
import { LATEST_RELEASE, RELEASES, formatBytes } from "../data/releases";
import { FAQ_ITEMS } from "../seo/faq";

export function HomePage() {
  const [heroTheme, setHeroTheme] = useState<"dark" | "light">("dark");
  const [selectedIcon, setSelectedIcon] = useState(STUDIO_ICONS[0]);

  const heroImg = heroTheme === "dark" ? shotDefault : shotLight;
  const dmgSize = formatBytes(LATEST_RELEASE.assets.dmg?.sizeBytes ?? 0);
  const recentReleases = RELEASES.slice(0, 4);

  return (
    <div className="wrap">
      {/* HERO */}
      <section className="hero">
        <div className="hero-head">
          <h1 className="hero-title">
            Color, film craft, and studio speed for Mac.
          </h1>
          <p className="hero-lede">
            Darkrune is a free, open-source (MIT) RAW photo editor for macOS on Apple Silicon,
            built in Rust with a Metal GPU pipeline.
          </p>
          <p className="hero-sub">
            A fast Lightroom alternative and analog studio for photographers and graphic
            designers. No subscriptions, no accounts, and your files stay on your Mac.
          </p>

          <div className="hero-actions">
            <DownloadLink href="/download/macos" className="pill pill-primary">
              Download for macOS ↓
            </DownloadLink>
            <Link to="/docs" className="pill pill-secondary">
              How it works
            </Link>
          </div>
          <p className="hero-note">
            Free &amp; open source · macOS {appFacts.minMacOS} Apple Silicon
            {dmgSize ? ` · ${dmgSize} download` : ""}
          </p>
          <InstallBlock />
        </div>

        {/* FRAMED REAL APP SHOWCASE */}
        <div className="stage-frame">
          <img
            src={heroImg}
            alt={
              heroTheme === "dark"
                ? "Darkrune dark studio workspace with Ambient Image Lighting"
                : "Darkrune light studio workspace"
            }
            width={2048}
            height={1295}
            className="app-window-img"
            decoding="async"
            fetchPriority="high"
          />

          <div className="stage-controls">
            <span className="stage-caption">
              {heroTheme === "dark"
                ? "Dark Studio: subtle ambient light glows from your photo"
                : "Light Studio: calm archival canvas for bright rooms"}
            </span>
            <div className="segmented" role="group" aria-label="Workspace theme preview">
              <button
                type="button"
                className={`seg-btn${heroTheme === "dark" ? " is-active" : ""}`}
                onClick={() => setHeroTheme("dark")}
              >
                Dark
              </button>
              <button
                type="button"
                className={`seg-btn${heroTheme === "light" ? " is-active" : ""}`}
                onClick={() => setHeroTheme("light")}
              >
                Light
              </button>
            </div>
          </div>
        </div>
      </section>

      {/* ALTERNATING MINIMAL FEATURE SHOWCASE BANDS */}
      <section className="bands" aria-label="Core features">
        <article className="feature-band">
          <div className="band-copy">
            <h2>Studio color and real analog craft</h2>
            <p>
              Grade RAW photos on a GPU-accelerated Metal pipeline with 3-way color wheels, tone
              curves, and natural skin tones, then add film halation, cotton paper textures,
              risograph grain, and 17 blend modes for posters, album art, and editorial spreads.
            </p>
            <Link to="/docs" className="accent-link">
              Explore what Darkrune can do →
            </Link>
          </div>
          <div className="band-visual">
            <div className="stage-frame-soft">
              <img
                src={shotColor}
                alt="Darkrune 3-Way Color Balance wheels and histogram"
                width={2048}
                height={1295}
                loading="lazy"
                className="app-window-img"
              />
            </div>
          </div>
        </article>

        <article className="feature-band is-reversed">
          <div className="band-copy">
            <h2>Open any folder. Export anywhere.</h2>
            <p>
              Start editing the moment you open a folder, with no slow catalog imports or locked
              libraries. Refine with one-click AI subject masks, and export crisp 16-bit PSDs,
              TIFFs, WebPs, or JPEGs ready for print or web.
            </p>
            <Link to="/compare" className="accent-link">
              Compare with Capture One &amp; Lightroom →
            </Link>
          </div>
          <div className="band-visual">
            <div className="stage-frame-soft">
              <img
                src={shotFilmstrip}
                alt="Darkrune folder session filmstrip and reusable styles"
                width={2048}
                height={1295}
                loading="lazy"
                className="app-window-img"
              />
            </div>
          </div>
        </article>

        <article className="feature-band">
          <div className="band-copy">
            <h2>Works with any AI agent</h2>
            <p>
              Connect Claude, Cursor, Antigravity, or any MCP agent, or run batch edits from the
              command line. Match a whole shoot, try analog looks on a project folder, or watch
              changes appear live on your canvas with ⌘Z undo.
            </p>
            <Link to="/agents" className="accent-link">
              Connect an agent →
            </Link>
          </div>
          <div className="band-visual">
            <div className="stage-frame-soft">
              <div className="mini-terminal">
                <div className="mini-terminal-bar">
                  <div className="traffic-dots" aria-hidden="true">
                    <span />
                    <span />
                    <span />
                  </div>
                  <span className="mono">MCP &amp; CLI · works with any agent</span>
                </div>
                <pre>
                  <code>
                    <span className="t-comment"># Ask your AI agent or run a quick command</span>
                    {"\n"}
                    <span className="t-cmd">dr</span> edit portrait.ARW --set exposure=+0.45
                    --set temperature=5600{"\n"}
                    <span className="t-cmd">dr</span> look apply portrait.ARW &quot;Portra 400
                    Cotton Print&quot;{"\n"}
                    <span className="t-cmd">dr</span> export portrait.ARW --format psd16
                    --color-space display-p3{"\n"}
                    <span className="t-ok">✓</span> updated live on canvas · ready for print or
                    Photoshop
                  </code>
                </pre>
              </div>
            </div>
          </div>
        </article>
      </section>

      {/* 3-CARD ESSENTIALS */}
      <section className="section-block">
        <h2 className="section-heading">Why creatives switch</h2>
        <div className="grid-3">
          <article className="card">
            <div>
              <h3>Built for Apple Silicon speed</h3>
              <p>
                Opens folders in a blink, zooms smoothly at 120Hz, and exports at full 16-bit
                precision, all in a {dmgSize || "small"} Mac app instead of gigabytes of bloat.
              </p>
            </div>
          </article>

          <article className="card">
            <div>
              <h3>Free, private, and yours</h3>
              <p>
                Open source and free forever. Your photos and design files never leave your Mac,
                with no subscriptions, no accounts, and no originals ever overwritten.
              </p>
            </div>
          </article>

          <article className="card">
            <div>
              <h3>A studio you can make yours</h3>
              <p>
                Ambient Lighting that softly echoes your image, Light &amp; Dark themes, and{" "}
                {appFacts.dockIcons.length} custom app icons you can switch live in your Dock.
              </p>
            </div>
            <div>
              <div className="icon-strip" role="radiogroup" aria-label="Preview Darkrune Dock icons">
                {STUDIO_ICONS.map((icon) => (
                  <button
                    key={icon.id}
                    type="button"
                    role="radio"
                    aria-checked={selectedIcon.id === icon.id}
                    aria-label={icon.name}
                    className={`icon-chip${selectedIcon.id === icon.id ? " is-active" : ""}`}
                    onClick={() => setSelectedIcon(icon)}
                  >
                    <img src={icon.src} alt="" width={34} height={34} loading="lazy" />
                  </button>
                ))}
              </div>
              <span className="icon-strip-label">{selectedIcon.name}</span>
            </div>
          </article>
        </div>
      </section>

      {/* 4-CARD RECENT UPDATES STRIP */}
      <section className="section-block">
        <h2 className="section-heading">Changelog</h2>
        <div className="changelog-strip">
          {recentReleases.map((rel) => (
            <Link key={rel.tag} to={`/changelog#${rel.tag}`} className="changelog-tile">
              <div className="changelog-tile-meta">
                <span className="tag-badge">{rel.tag}</span>
                <span>{rel.dateFormatted}</span>
              </div>
              <div className="changelog-tile-title">{rel.title}</div>
            </Link>
          ))}
        </div>
        <div className="strip-more">
          <Link to="/changelog" className="accent-link">
            See all release notes →
          </Link>
        </div>
      </section>

      <section className="section-block" aria-labelledby="faq-heading">
        <h2 id="faq-heading" className="section-heading">
          FAQ
        </h2>
        <div className="faq-list">
          {FAQ_ITEMS.map((item) => (
            <article key={item.question} className="faq-item">
              <h3>{item.question}</h3>
              <p>{item.answer}</p>
            </article>
          ))}
        </div>
      </section>

      {/* CENTERED MINIMAL FINAL CTA */}
      <section className="final-cta">
        <h2>Start creating with Darkrune.</h2>
        <DownloadLink href="/download/macos" className="pill pill-primary">
          Download for macOS ↓
        </DownloadLink>
      </section>
    </div>
  );
}
