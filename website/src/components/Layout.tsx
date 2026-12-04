import { useEffect, useRef, useState } from "react";
import { Link, NavLink, Outlet, useLocation } from "react-router-dom";
import { STUDIO_ICONS } from "../data/icons";
import { APPCAST_URL, REPO_URL } from "../data/releases";
import { Seo } from "../seo/Seo";
import { DownloadLink } from "./DownloadLink";

const APP_ICON_SRC = STUDIO_ICONS[0].src;

export function Layout() {
  const { pathname, hash } = useLocation();
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const menuButtonRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    setMobileMenuOpen(false);
    if (!hash) {
      window.scrollTo({ top: 0, behavior: "auto" });
    } else {
      const target = document.getElementById(hash.slice(1));
      if (target) target.scrollIntoView({ behavior: "smooth" });
    }
  }, [pathname, hash]);

  useEffect(() => {
    if (!mobileMenuOpen) {
      document.body.classList.remove("nav-drawer-open");
      return;
    }

    document.body.classList.add("nav-drawer-open");

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setMobileMenuOpen(false);
        menuButtonRef.current?.focus();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      document.body.classList.remove("nav-drawer-open");
    };
  }, [mobileMenuOpen]);

  return (
    <>
      <Seo />
      <header className={`nav${mobileMenuOpen ? " is-menu-open" : ""}`}>
        <div className="wrap nav-inner">
          <Link to="/" className="brand" aria-label="Darkrune home">
            <img
              src={APP_ICON_SRC}
              alt="Darkrune icon"
              width={26}
              height={26}
              className="brand-icon"
            />
            <span>Darkrune</span>
          </Link>

          <nav className="nav-center" aria-label="Primary">
            <NavLink
              to="/docs"
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Docs
            </NavLink>
            <NavLink
              to="/compare"
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Compare
            </NavLink>
            <NavLink
              to="/agents"
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Agents
            </NavLink>
            <NavLink
              to="/changelog"
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Changelog
            </NavLink>
          </nav>

          <div className="nav-right">
            <a
              href={REPO_URL}
              target="_blank"
              rel="noopener noreferrer"
              className="nav-link nav-desktop-only"
            >
              GitHub
            </a>
            <DownloadLink href="/download/macos" className="pill pill-sm pill-primary">
              Download
            </DownloadLink>
            <button
              ref={menuButtonRef}
              type="button"
              className="nav-menu-toggle"
              aria-expanded={mobileMenuOpen}
              aria-controls="mobile-nav-drawer"
              aria-label={mobileMenuOpen ? "Close navigation menu" : "Open navigation menu"}
              onClick={() => setMobileMenuOpen((open) => !open)}
            >
              <span className="nav-menu-icon" aria-hidden="true">
                <span />
                <span />
              </span>
            </button>
          </div>
        </div>

        <div
          className="nav-mobile-backdrop"
          hidden={!mobileMenuOpen}
          aria-hidden="true"
          onClick={() => {
            setMobileMenuOpen(false);
            menuButtonRef.current?.focus();
          }}
        />

        <nav
          id="mobile-nav-drawer"
          className="nav-mobile-drawer"
          aria-label="Mobile navigation"
          hidden={!mobileMenuOpen}
        >
          <div className="wrap nav-mobile-drawer-inner">
            <div className="nav-mobile-links">
              <NavLink
                to="/"
                end
                className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
                onClick={() => setMobileMenuOpen(false)}
              >
                Home
              </NavLink>
              <NavLink
                to="/docs"
                className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
                onClick={() => setMobileMenuOpen(false)}
              >
                Docs
              </NavLink>
              <NavLink
                to="/compare"
                className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
                onClick={() => setMobileMenuOpen(false)}
              >
                Compare
              </NavLink>
              <NavLink
                to="/agents"
                className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
                onClick={() => setMobileMenuOpen(false)}
              >
                Agents
              </NavLink>
              <NavLink
                to="/changelog"
                className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
                onClick={() => setMobileMenuOpen(false)}
              >
                Changelog
              </NavLink>
              <a
                href={REPO_URL}
                target="_blank"
                rel="noopener noreferrer"
                className="nav-mobile-link nav-mobile-link-external"
                onClick={() => setMobileMenuOpen(false)}
              >
                <span>GitHub</span>
                <span aria-hidden="true">↗</span>
              </a>
            </div>

            <div className="nav-mobile-cta">
              <DownloadLink href="/download/macos" className="pill pill-primary nav-mobile-download">
                Download for macOS ↓
              </DownloadLink>
            </div>
          </div>
        </nav>
      </header>

      <main inert={mobileMenuOpen || undefined}>
        <Outlet />
      </main>

      <footer className="footer" inert={mobileMenuOpen || undefined}>
        <div className="wrap">
          <div className="footer-grid">
            <div className="footer-col">
              <Link to="/" className="brand">
                <img
                  src={APP_ICON_SRC}
                  alt=""
                  width={24}
                  height={24}
                  className="brand-icon"
                />
                <span>Darkrune</span>
              </Link>
              <p className="footnote">
                A fast, free RAW photo editor and analog darkroom for macOS.
              </p>
            </div>

            <div className="footer-col">
              <h4>Product</h4>
              <ul>
                <li><Link to="/">Home</Link></li>
                <li><Link to="/docs">Docs &amp; Guide</Link></li>
                <li><Link to="/compare">Compare</Link></li>
                <li><Link to="/agents">Connect an Agent</Link></li>
                <li><DownloadLink href="/download/macos">Download for macOS</DownloadLink></li>
              </ul>
            </div>

            <div className="footer-col">
              <h4>Updates</h4>
              <ul>
                <li><Link to="/changelog">Changelog</Link></li>
                <li><a href="/rss.xml">RSS Feed</a></li>
                <li>
                  <a href={APPCAST_URL} target="_blank" rel="noopener noreferrer">
                    Sparkle Appcast
                  </a>
                </li>
              </ul>
            </div>

            <div className="footer-col">
              <h4>Open Source</h4>
              <ul>
                <li>
                  <a href={REPO_URL} target="_blank" rel="noopener noreferrer">
                    GitHub
                  </a>
                </li>
                <li>
                  <a
                    href={`${REPO_URL}/blob/main/docs/CAPTURE_ONE_PARITY.md`}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    Feature Parity Roadmap
                  </a>
                </li>
                <li>
                  <a
                    href={`${REPO_URL}/blob/main/LICENSE`}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    MIT License
                  </a>
                </li>
                <li><a href="/llms.txt">llms.txt</a></li>
              </ul>
            </div>
          </div>

          <div className="footer-bottom">
            <span>Darkrune · Free &amp; Open Source (MIT)</span>
            <span>macOS 14+ Apple Silicon · Your files stay on your Mac</span>
          </div>
        </div>
      </footer>
    </>
  );
}
