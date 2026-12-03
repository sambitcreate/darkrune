import { useEffect } from "react";
import { formatBytes, RELEASES } from "../data/releases";

export function ChangelogPage() {
  useEffect(() => {
    document.title = "Changelog — Darkrune";
  }, []);

  return (
    <div className="wrap">
      <section className="page-header">
        <div className="page-kicker">Changelog</div>
        <h1>Release Notes</h1>
        <p>Latest updates, macOS builds, and checksums synced directly from GitHub Releases.</p>
      </section>

      <div className="changelog-list">
        {RELEASES.map((rel, idx) => (
          <article key={rel.tag} id={rel.tag} className="changelog-entry">
            <div className="changelog-date">{rel.dateFormatted}</div>

            <div className="changelog-content">
              <span className="tag-badge">{rel.tag}</span>
              <h2>{rel.title}</h2>
              {rel.summary && <p className="changelog-summary">{rel.summary}</p>}

              {rel.bullets.length > 0 && (
                <ul className="changelog-bullets">
                  {rel.bullets.map((item) => (
                    <li key={item}>{item}</li>
                  ))}
                </ul>
              )}

              <div className="changelog-links">
                {rel.assets.dmg && (
                  <a
                    href={rel.assets.dmg.url}
                    className={`pill pill-sm ${idx === 0 ? "pill-primary" : "pill-secondary"}`}
                  >
                    Download DMG ({formatBytes(rel.assets.dmg.sizeBytes)})
                  </a>
                )}
                {!rel.assets.dmg && rel.assets.tarball && (
                  <a href={rel.assets.tarball.url} className="pill pill-sm pill-secondary">
                    Download Tarball ({formatBytes(rel.assets.tarball.sizeBytes)})
                  </a>
                )}
                <a
                  href={rel.htmlUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="pill pill-sm pill-ghost"
                >
                  GitHub ↗
                </a>
                {rel.assets.checksumsUrl && (
                  <a
                    href={rel.assets.checksumsUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="pill pill-sm pill-ghost"
                  >
                    SHA-256
                  </a>
                )}
              </div>
            </div>
          </article>
        ))}
      </div>

      <div className="section-block" />
    </div>
  );
}
