import { useEffect } from "react";
import { Link, NavLink, Outlet, useLocation } from "react-router-dom";
import appFacts from "../data/app-facts.json";
import { STUDIO_ICONS } from "../data/icons";
import { APPCAST_URL, REPO_URL } from "../data/releases";
import { DownloadLink } from "./DownloadLink";
import { Seo } from "../seo/Seo";

const APP_ICON_SRC = STUDIO_ICONS[0].src;

export function Layout() {
  const { pathname, hash } = useLocation();

  useEffect(() => {
    if (!hash) {
      window.scrollTo({ top: 0, behavior: "auto" });
    } else {
      const target = document.getElementById(hash.slice(1));
      if (target) target.scrollIntoView({ behavior: "smooth" });
    }
  }, [pathname, hash]);

  return (
    <>
      <Seo />
      <header className="nav">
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
              end
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Docs
            </NavLink>
            <NavLink
              to="/compare"
              end
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Compare
            </NavLink>
            <NavLink
              to="/agents"
              end
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Agents
            </NavLink>
            <NavLink
              to="/changelog"
              end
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
              className="nav-link"
            >
              GitHub
            </a>
            <DownloadLink href="/download/macos" className="pill pill-sm pill-primary">
              Download
            </DownloadLink>
          </div>
        </div>

        <nav className="nav-mobile-bar" aria-label="Mobile navigation">
          <div className="wrap nav-mobile-bar-inner">
            <NavLink
              to="/"
              end
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Home
            </NavLink>
            <NavLink
              to="/docs"
              end
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Docs
            </NavLink>
            <NavLink
              to="/compare"
              end
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Compare
            </NavLink>
            <NavLink
              to="/agents"
              end
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Agents
            </NavLink>
            <NavLink
              to="/changelog"
              end
              className={({ isActive }) => `nav-link${isActive ? " is-active" : ""}`}
            >
              Changelog
            </NavLink>
          </div>
        </nav>
      </header>

      <main>
        <Outlet />
      </main>

      <footer className="footer">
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
              <h2>Product</h2>
              <ul>
                <li><Link to="/">Home</Link></li>
                <li><Link to="/docs">Docs &amp; Guide</Link></li>
                <li><Link to="/compare">Compare</Link></li>
                <li><Link to="/agents">Connect an Agent</Link></li>
                <li>
                  <DownloadLink href="/download/macos">Download for macOS</DownloadLink>
                </li>
              </ul>
            </div>

            <div className="footer-col">
              <h2>Updates</h2>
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
              <h2>Open Source</h2>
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
              </ul>
            </div>
          </div>

          <div className="footer-bottom">
            <span>Darkrune · Free &amp; Open Source (MIT)</span>
            <span>
              macOS {appFacts.minMacOS} Apple Silicon · Your files stay on your Mac
            </span>
          </div>
        </div>
      </footer>
    </>
  );
}
