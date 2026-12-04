import { useState } from "react";
import { DownloadLink } from "../components/DownloadLink";
import {
  COMPARE_ROWS,
  COMPARE_TABS,
  COMPARISON_LAST_CHECKED,
  type CompareCat,
} from "../data/comparison";
import { LATEST_RELEASE, REPO_URL } from "../data/releases";

export function ComparePage() {
  const [cat, setCat] = useState<"all" | CompareCat>("all");

  const visibleRows =
    cat === "all" ? COMPARE_ROWS : COMPARE_ROWS.filter((r) => r.cat === cat);

  return (
    <div className="wrap">
      <section className="page-header">
        <div className="page-kicker">Comparison</div>
        <h1>Darkrune vs. Capture One &amp; Lightroom</h1>
        <p>
          An honest side-by-side look at a free, GPU-accelerated Lightroom alternative versus
          Capture One Pro and Adobe Lightroom: speed, color tools, local files, pricing, and where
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
        <table className="compare-table">
          <thead>
            <tr>
              <th scope="col">Feature</th>
              <th scope="col" className="col-dr">
                Darkrune ({LATEST_RELEASE.tag})
              </th>
              <th scope="col">Capture One Pro</th>
              <th scope="col">Adobe Lightroom</th>
            </tr>
          </thead>
          <tbody>
            {visibleRows.map((row) => (
              <tr key={row.id}>
                <th scope="row">{row.dimension}</th>
                <td className="col-dr">
                  {row.badge === "edge" && <span className="dot-edge" aria-hidden="true" />}
                  {row.darkrune}
                </td>
                <td>{row.captureOne}</td>
                <td>{row.lightroom}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <p className="footnote compare-freshness">
        Last checked:{" "}
        {COMPARISON_LAST_CHECKED
          ? COMPARISON_LAST_CHECKED
          : "pending verification (competitor prices below are existing late-2026 site copy)"}
        . Capture One and Adobe figures should be re-checked against{" "}
        <a href="https://www.captureone.com/en/plans-pricing" rel="noopener noreferrer">
          Capture One pricing
        </a>{" "}
        and{" "}
        <a href="https://www.adobe.com/creativecloud/plans.html" rel="noopener noreferrer">
          Adobe Creative Cloud plans
        </a>
        . * Only two optional outbound endpoints exist in Darkrune: Sparkle 2 update checks (disable
        via <code>DARKRUNE_DISABLE_UPDATER=1</code>) and user-initiated SAM 2.1/3 model downloads
        (offline import supported).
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
