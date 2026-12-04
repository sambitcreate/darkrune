import { Link } from "react-router-dom";

export function NotFoundPage() {
  return (
    <div className="wrap">
      <section className="final-cta">
        <h1>Page not found.</h1>
        <div className="not-found-copy">
          <p>
            That URL is not a page on darkrune.app. Darkrune is a free, open-source RAW photo
            editor for Apple Silicon Macs. The public site has a short set of pages: the home
            overview, a creative guide, an honest comparison with Capture One and Lightroom, an
            agents guide for MCP and the dr CLI, and a changelog synced from GitHub Releases.
          </p>
          <p>
            If you followed an old bookmark, try Home or Docs. Download shortcuts live at
            /download and send you to the latest signed DMG. Nothing else is published here: no
            blog, no account pages, and no documentation sub-routes yet.
          </p>
        </div>
        <div className="hero-actions">
          <Link to="/" className="pill pill-primary">
            Back to Darkrune
          </Link>
          <Link to="/docs" className="pill pill-secondary">
            Docs
          </Link>
          <Link to="/compare" className="pill pill-secondary">
            Compare
          </Link>
        </div>
      </section>
    </div>
  );
}
