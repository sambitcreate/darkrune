import { useState } from "react";
import { DownloadLink } from "../components/DownloadLink";
import {
  COMPARE_ROWS,
  COMPARE_TABS,
  COMPARISON_LAST_CHECKED,
  type CompareCat,
} from "../data/comparison";
import { LATEST_RELEASE, REPO_URL } from "../data/releases";
import "../styles/mobile-data.css";

export function ComparePage() {
  const [cat, setCat] = useState<"all" | CompareCat>("all");

  const visibleRows =
    cat === "all" ? COMPARE_ROWS : COMPARE_ROWS.filter((r) => r.cat === cat);

  return (
    <div className="wrap compare-page">
      <section className="page-header">
        <div className="page-kicker">Comparison</div>
        <h1>Darkrune vs. Capture One &amp; Lightroom</h1>
        <p>
          An honest side-by-side look at speed, color tools, local files, pricing, and where
          Darkrune still has items on its roadmap.
        </p>
      </section>

      <div className="filter-row" role="group" aria-label="Filter comparison categories">
        {COMPARE_TABS.map((tab) => (
          <button
            key={tab.id}
            type="button"
            className={`pill pill-sm pill-ghost${cat === tab.id ? " is-active" : ""}`}
            aria-pressed={cat === tab.id}
            onClick={() => setCat(tab.id)}
          >
            {tab.label}
          </button>
        ))}
      </div>

      <div className="table-card">
        <table className="compare-table" role="table">
          <thead role="rowgroup">
            <tr role="row">
              <th scope="col" role="columnheader">Feature</th>
              <th scope="col" role="columnheader" className="col-dr">
                Darkrune ({LATEST_RELEASE.tag})
              </th>
              <th scope="col" role="columnheader">Capture One Pro</th>
              <th scope="col" role="columnheader">Adobe Lightroom</th>
            </tr>
          </thead>
          <tbody role="rowgroup">
            {visibleRows.map((row) => (
              <tr key={row.id} role="row">
                <th scope="row" role="rowheader">{row.dimension}</th>
                <td
                  role="cell"
                  className="col-dr"
                  data-label={`Darkrune (${LATEST_RELEASE.tag})`}
                >
                  <span className="compare-cell-val">
                    {row.badge === "edge" && <span className="dot-edge" aria-hidden="true" />}
                    {row.darkrune}
                  </span>
                </td>
                <td role="cell" data-label="Capture One Pro">
                  <span className="compare-cell-val">{row.captureOne}</span>
                </td>
                <td role="cell" data-label="Adobe Lightroom">
                  <span className="compare-cell-val">{row.lightroom}</span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <p className="footnote">
        Last checked: {COMPARISON_LAST_CHECKED} against published Capture One Pro and Adobe
        Lightroom plans. * Only two optional outbound endpoints exist in Darkrune: Sparkle 2 update
        checks (disable via <code>DARKRUNE_DISABLE_UPDATER=1</code>) and user-initiated SAM 2.1/3
        model downloads (offline import supported).
      </p>

      <div className="hero-actions">
        <DownloadLink href="/download/macos" className="pill pill-primary">
          Download for macOS ↓
        </DownloadLink>
        <a
          href={`${REPO_URL}/blob/main/docs/CAPTURE_ONE_PARITY.md`}
          target="_blank"
          rel="noopener noreferrer"
          className="pill pill-secondary"
        >
          Full Capture One Parity Audit ↗
        </a>
      </div>

      <div className="section-block" />
    </div>
  );
}
