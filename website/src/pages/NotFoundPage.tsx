import { Link } from "react-router-dom";

export function NotFoundPage() {
  return (
    <div className="wrap">
      <section className="final-cta">
        <h2>Page not found.</h2>
        <Link to="/" className="pill pill-primary">
          Back to Darkrune
        </Link>
      </section>
    </div>
  );
}
