import { Link } from "react-router-dom";

export function NotFoundPage() {
  return (
    <div className="wrap">
      <section className="final-cta">
        <h1>Page not found.</h1>
        <p className="not-found-sub">
          The page you are looking for does not exist on darkrune.app.
        </p>
        <div className="not-found-links">
          <Link to="/" className="pill pill-primary not-found-primary">
            Back to Darkrune
          </Link>
          <Link to="/docs" className="pill pill-secondary">
            Docs
          </Link>
          <Link to="/compare" className="pill pill-secondary">
            Compare
          </Link>
          <Link to="/agents" className="pill pill-secondary">
            Agents
          </Link>
          <Link to="/changelog" className="pill pill-secondary">
            Changelog
          </Link>
        </div>
      </section>
    </div>
  );
}
