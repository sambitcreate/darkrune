import { useCallback, useEffect, useRef, useState } from "react";
import { Link, NavLink, Outlet, useLocation } from "react-router-dom";
import { STUDIO_ICONS } from "../data/icons";
import { APPCAST_URL, REPO_URL } from "../data/releases";
import { Seo } from "../seo/Seo";
import { DownloadLink } from "./DownloadLink";

const APP_ICON_SRC = STUDIO_ICONS[0].src;
const MOBILE_NAV_MEDIA_QUERY = "(max-width: 820px)";
const FOCUSABLE_SELECTOR =
  'a[href], button:not([disabled]), [tabindex]:not([tabindex="-1"])';

function getVisibleFocusables(container: HTMLElement | null): HTMLElement[] {
  if (!container) return [];
  return Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter((el) => {
    if (el.hidden) return false;
    const style = window.getComputedStyle(el);
    if (style.display === "none" || style.visibility === "hidden") return false;
    return el.getClientRects().length > 0;
  });
}

export function Layout() {
  const { pathname, hash } = useLocation();
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const headerRef = useRef<HTMLElement>(null);
  const drawerRef = useRef<HTMLElement>(null);
  const menuButtonRef = useRef<HTMLButtonElement>(null);

  const closeMenu = useCallback((restoreFocus = false) => {
    document.documentElement.classList.remove("nav-drawer-open");
    setMobileMenuOpen(false);
    if (restoreFocus && window.matchMedia(MOBILE_NAV_MEDIA_QUERY).matches) {
      menuButtonRef.current?.focus();
    }
  }, []);

  useEffect(() => {
    if (!mobileMenuOpen) {
      document.documentElement.classList.remove("nav-drawer-open");
      return;
    }

    const mql = window.matchMedia(MOBILE_NAV_MEDIA_QUERY);
    if (!mql.matches) {
      document.documentElement.classList.remove("nav-drawer-open");
      setMobileMenuOpen(false);
      return;
    }

    document.documentElement.classList.add("nav-drawer-open");

    const initialDrawerFocusables = getVisibleFocusables(drawerRef.current);
    initialDrawerFocusables[0]?.focus();

    const onMediaChange = (event: MediaQueryListEvent) => {
      if (!event.matches) {
        document.documentElement.classList.remove("nav-drawer-open");
        setMobileMenuOpen(false);
      }
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        closeMenu(true);
        return;
      }

      if (event.key !== "Tab") return;

      const focusables = [
        ...getVisibleFocusables(headerRef.current),
        ...getVisibleFocusables(drawerRef.current),
      ];
      if (focusables.length === 0) return;

      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;

      if (event.shiftKey) {
        if (!active || active === first || !focusables.includes(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (!active || active === last || !focusables.includes(active)) {
        event.preventDefault();
        first.focus();
      }
    };

    mql.addEventListener("change", onMediaChange);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      mql.removeEventListener("change", onMediaChange);
      window.removeEventListener("keydown", onKeyDown);
      document.documentElement.classList.remove("nav-drawer-open");
    };
  }, [mobileMenuOpen, closeMenu]);

  useEffect(() => {
    document.documentElement.classList.remove("nav-drawer-open");
    setMobileMenuOpen(false);
    if (!hash) {
      window.scrollTo({ top: 0, behavior: "auto" });
      return;
    }

    let id = hash.slice(1);
    try {
      id = decodeURIComponent(id);
    } catch {
      // Keep raw hash fragment if percent-encoding is malformed
    }
    const target = document.getElementById(id);
    if (target) {
      const behavior: ScrollBehavior = window.matchMedia("(prefers-reduced-motion: reduce)").matches
        ? "auto"
        : "smooth";
      target.scrollIntoView({ behavior });
    }
  }, [pathname, hash]);

  const handleToggleClick = () => {
    if (mobileMenuOpen) {
      closeMenu(true);
    } else if (window.matchMedia(MOBILE_NAV_MEDIA_QUERY).matches) {
      setMobileMenuOpen(true);
    }
  };

  const handleDrawerLinkClick = (targetPath?: string) => {
    const isSameRoute = targetPath === undefined || pathname === targetPath;
    closeMenu(isSameRoute);
  };

  return (
    <>
      <Seo />
      <a href="#main-content" className="skip-link">
        Skip to main content
      </a>

      <header ref={headerRef} className={`nav${mobileMenuOpen ? " is-menu-open" : ""}`}>
        <div className="wrap nav-inner">
          <Link
            to="/"
            className="brand"
            aria-label="Darkrune home"
            onClick={() => closeMenu(false)}
          >
            <img
              src={APP_ICON_SRC}
              alt=""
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
            <DownloadLink
              href="/download/macos"
              className="pill pill-sm pill-primary"
              onClick={() => closeMenu(false)}
            >
              Download
            </DownloadLink>
            <button
              ref={menuButtonRef}
              type="button"
              className="nav-menu-toggle"
              aria-expanded={mobileMenuOpen}
              aria-controls="mobile-nav-drawer"
              aria-label={mobileMenuOpen ? "Close navigation menu" : "Open navigation menu"}
              onClick={handleToggleClick}
            >
              <span className="nav-menu-icon" aria-hidden="true">
                <span />
                <span />
              </span>
            </button>
          </div>
        </div>
      </header>

      <div
        className="nav-mobile-backdrop"
        hidden={!mobileMenuOpen}
        aria-hidden="true"
        onClick={() => closeMenu(true)}
      />

      <nav
        ref={drawerRef}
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
              onClick={() => handleDrawerLinkClick("/")}
            >
              Home
            </NavLink>
            <NavLink
              to="/docs"
              className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
              onClick={() => handleDrawerLinkClick("/docs")}
            >
              Docs
            </NavLink>
            <NavLink
              to="/compare"
              className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
              onClick={() => handleDrawerLinkClick("/compare")}
            >
              Compare
            </NavLink>
            <NavLink
              to="/agents"
              className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
              onClick={() => handleDrawerLinkClick("/agents")}
            >
              Agents
            </NavLink>
            <NavLink
              to="/changelog"
              className={({ isActive }) => `nav-mobile-link${isActive ? " is-active" : ""}`}
              onClick={() => handleDrawerLinkClick("/changelog")}
            >
              Changelog
            </NavLink>
            <a
              href={REPO_URL}
              target="_blank"
              rel="noopener noreferrer"
              className="nav-mobile-link nav-mobile-link-external"
              onClick={() => handleDrawerLinkClick()}
            >
              <span>GitHub</span>
              <span aria-hidden="true">↗</span>
            </a>
          </div>

          <div className="nav-mobile-cta">
            <DownloadLink
              href="/download/macos"
              className="pill pill-primary nav-mobile-download"
              onClick={() => closeMenu(true)}
            >
              Download for macOS ↓
            </DownloadLink>
          </div>
        </div>
      </nav>

      <main id="main-content" tabIndex={-1} inert={mobileMenuOpen || undefined}>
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
              <h2>Product</h2>
              <ul>
                <li><Link to="/">Home</Link></li>
                <li><Link to="/docs">Docs &amp; Guide</Link></li>
                <li><Link to="/compare">Compare</Link></li>
                <li><Link to="/agents">Connect an Agent</Link></li>
                <li><DownloadLink href="/download/macos">Download for macOS</DownloadLink></li>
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
