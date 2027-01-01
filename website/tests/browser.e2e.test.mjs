import assert from "node:assert/strict";
import { after, before, describe, it } from "node:test";
import { launchCdpBrowser } from "./helpers/cdp.mjs";
import { startDistServer } from "./helpers/server.mjs";

const ALL_ROUTES = ["/", "/docs", "/compare", "/agents", "/changelog", "/does-not-exist"];

const MATRIX_VIEWPORTS = [
  { name: "320x568", width: 320, height: 568 },
  { name: "375x667", width: 375, height: 667 },
  { name: "390x844", width: 390, height: 844 },
  { name: "667x375", width: 667, height: 375 },
  { name: "768x1024", width: 768, height: 1024 },
  { name: "820x1180", width: 820, height: 1180 },
  { name: "821x1180", width: 821, height: 1180 },
  { name: "1024x768", width: 1024, height: 768 },
  { name: "1280x800", width: 1280, height: 800 },
  { name: "1440x900", width: 1440, height: 900 },
];

const DRAWER_VIEWPORTS = [
  { name: "320x568", width: 320, height: 568, landscape: false },
  { name: "375x667", width: 375, height: 667, landscape: false },
  { name: "390x844", width: 390, height: 844, landscape: false },
  { name: "430x932", width: 430, height: 932, landscape: false },
  { name: "667x375", width: 667, height: 375, landscape: true },
];

let server;
let browser;

function assertCleanDiagnostics(contextLabel) {
  assert.deepEqual(
    browser.diagnostics.exceptions,
    [],
    `${contextLabel}: uncaught JS exceptions`
  );
  assert.deepEqual(
    browser.diagnostics.cspViolations,
    [],
    `${contextLabel}: CSP violations under strict dist/_headers`
  );
  assert.deepEqual(
    browser.diagnostics.consoleErrors,
    [],
    `${contextLabel}: console.error messages`
  );
  const hydrationWarnings = browser.diagnostics.consoleWarnings.filter((w) =>
    /hydrat|did not match|mismatch/i.test(w)
  );
  assert.deepEqual(
    hydrationWarnings,
    [],
    `${contextLabel}: React hydration warnings`
  );
}

before(async () => {
  server = await startDistServer();
  browser = await launchCdpBrowser();
});

after(async () => {
  if (browser) await browser.close();
  if (server) await server.close();
});

describe("Headless Chrome E2E — Hydration, Strict CSP & Runtime A11y", () => {
  it("hydrates all 6 routes cleanly with zero console/CSP errors, valid headings/landmarks, and WCAG AA contrast", async () => {
    await browser.setViewport(1280, 800, { mobile: false });

    for (const route of ALL_ROUTES) {
      browser.resetDiagnostics();
      await browser.goto(`${server.baseUrl}${route}`);

      const audit = await browser.evalJs(() => {
        const headings = [...document.querySelectorAll("h1,h2,h3,h4,h5,h6")].map((el) => ({
          level: Number(el.tagName[1]),
          text: el.textContent.trim().slice(0, 60),
        }));
        const skipped = [];
        for (let i = 1; i < headings.length; i++) {
          if (headings[i].level > headings[i - 1].level + 1) {
            skipped.push(`H${headings[i - 1].level}->H${headings[i].level} (${headings[i].text})`);
          }
        }

        const unlabeledNavs = [...document.querySelectorAll("nav")]
          .filter((el) => !el.getAttribute("aria-label") && !el.getAttribute("aria-labelledby"))
          .map((el) => el.outerHTML.slice(0, 80));

        const skipLink = document.querySelector('a.skip-link[href="#main-content"]');
        const mainTarget = document.getElementById("main-content");

        const imgsMissingAlt = [...document.querySelectorAll("img")]
          .filter((img) => !img.hasAttribute("alt"))
          .map((img) => img.src);

        const inlineStyledEls = [
          document.documentElement,
          document.body,
          document.querySelector("header.nav"),
          document.querySelector(".nav-mobile-drawer"),
          document.querySelector(".nav-mobile-backdrop"),
        ]
          .filter(Boolean)
          .filter((el) => el.hasAttribute("style"))
          .map((el) => el.tagName);

        // Compute WCAG AA contrast across visible direct text nodes
        function parseRgba(str) {
          const m = str.match(/rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?\)/);
          if (!m) return null;
          return [Number(m[1]), Number(m[2]), Number(m[3]), m[4] === undefined ? 1 : Number(m[4])];
        }
        function composite(fg, bg) {
          const a = fg[3];
          return [
            fg[0] * a + bg[0] * (1 - a),
            fg[1] * a + bg[1] * (1 - a),
            fg[2] * a + bg[2] * (1 - a),
          ];
        }
        function relLum([r, g, b]) {
          const lin = (c) => {
            const s = c / 255;
            return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
          };
          return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
        }
        function contrast(c1, c2) {
          const l1 = relLum(c1);
          const l2 = relLum(c2);
          return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
        }
        function effectiveBg(el) {
          let cur = el;
          const layers = [];
          while (cur && cur.nodeType === 1) {
            const bg = parseRgba(getComputedStyle(cur).backgroundColor);
            if (bg && bg[3] > 0) layers.push(bg);
            cur = cur.parentElement;
          }
          let rgb = [17, 16, 14];
          for (const layer of layers.reverse()) rgb = composite(layer, rgb);
          return rgb;
        }

        const lowContrast = [];
        const seen = new Set();
        for (const el of document.querySelectorAll("p, span, a, button, li, dt, dd, th, td, h1, h2, h3, h4, code")) {
          const style = getComputedStyle(el);
          if (style.display === "none" || style.visibility === "hidden" || el.offsetWidth === 0) continue;
          if (el.closest(".sr-only, .skip-link")) continue;
          const directText = [...el.childNodes]
            .filter((n) => n.nodeType === 3 && n.textContent.trim())
            .map((n) => n.textContent.trim())
            .join(" ");
          if (!directText) continue;
          const fgRgba = parseRgba(style.color);
          if (!fgRgba) continue;
          const bg = effectiveBg(el);
          const fg = composite(fgRgba, bg);
          const ratio = contrast(fg, bg);
          const fontSize = parseFloat(style.fontSize);
          const fontWeight = parseFloat(style.fontWeight);
          const threshold = fontSize >= 24 || (fontSize >= 18.66 && fontWeight >= 700) ? 3.0 : 4.5;
          if (ratio < threshold) {
            const key = `${el.tagName}.${el.className}|${style.color}`;
            if (!seen.has(key)) {
              seen.add(key);
              lowContrast.push({
                selector: `${el.tagName.toLowerCase()}${el.className ? "." + String(el.className).trim().replace(/\s+/g, ".") : ""}`,
                text: directText.slice(0, 40),
                ratio: Number(ratio.toFixed(2)),
                threshold,
              });
            }
          }
        }

        return {
          h1Count: headings.filter((h) => h.level === 1).length,
          skipped,
          unlabeledNavs,
          hasSkipLink: Boolean(skipLink),
          hasMainTarget: Boolean(mainTarget),
          imgsMissingAlt,
          inlineStyledEls,
          lowContrast,
        };
      });

      assertCleanDiagnostics(`route ${route}`);
      assert.equal(audit.h1Count, 1, `${route}: expected exactly 1 <h1>`);
      assert.deepEqual(audit.skipped, [], `${route}: skipped heading levels`);
      assert.deepEqual(audit.unlabeledNavs, [], `${route}: unlabeled <nav> landmarks`);
      assert.ok(audit.hasSkipLink, `${route}: missing skip-to-content link`);
      assert.ok(audit.hasMainTarget, `${route}: missing #main-content target`);
      assert.deepEqual(audit.imgsMissingAlt, [], `${route}: images missing alt attribute`);
      assert.deepEqual(audit.inlineStyledEls, [], `${route}: forbidden runtime inline style attributes`);
      assert.deepEqual(audit.lowContrast, [], `${route}: WCAG AA contrast failures`);
    }
  });
});

describe("Headless Chrome E2E — Mobile Nav Drawer, Scroll Lock & Hit-Testing", () => {
  it("opens cleanly at scrollY = 0, 500, 1500, and max across portrait & short landscape viewports", async () => {
    browser.resetDiagnostics();

    for (const vp of DRAWER_VIEWPORTS) {
      await browser.setViewport(vp.width, vp.height, { mobile: true });
      await browser.goto(`${server.baseUrl}/`);

      const maxScroll = await browser.evalJs(
        () => Math.max(0, document.documentElement.scrollHeight - window.innerHeight)
      );
      const scrollTargets = [0, Math.min(500, maxScroll), Math.min(1500, maxScroll), maxScroll];

      for (const targetY of scrollTargets) {
        await browser.evalJs((y) => {
          window.scrollTo({ top: y, behavior: "instant" });
        }, targetY);
        await browser.waitFor(
          (y) => Math.abs(window.scrollY - y) <= 2,
          [targetY],
          { label: `${vp.name} scroll to ${targetY}` }
        );

        const beforeY = await browser.evalJs(() => window.scrollY);
        const togglePos = await browser.evalJs(() => {
          const r = document.querySelector(".nav-menu-toggle").getBoundingClientRect();
          return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
        });

        await browser.clickPoint(togglePos.x, togglePos.y);

        const state = await browser.evalJs(() => {
          const nav = document.querySelector("header.nav");
          const toggle = document.querySelector(".nav-menu-toggle");
          const backdrop = document.querySelector(".nav-mobile-backdrop");
          const drawer = document.getElementById("mobile-nav-drawer");
          const main = document.querySelector("main");
          const footer = document.querySelector("footer");
          const links = [...drawer.querySelectorAll(".nav-mobile-link")];

          const navRect = nav.getBoundingClientRect();
          const toggleRect = toggle.getBoundingClientRect();
          const backdropRect = backdrop.getBoundingClientRect();
          const drawerRect = drawer.getBoundingClientRect();

          const hitToggle = document.elementFromPoint(
            toggleRect.left + toggleRect.width / 2,
            toggleRect.top + toggleRect.height / 2
          );
          const firstLinkRect = links[0].getBoundingClientRect();
          const hitFirstLink = document.elementFromPoint(
            firstLinkRect.left + firstLinkRect.width / 2,
            firstLinkRect.top + firstLinkRect.height / 2
          );
          const secondLinkRect = links[1].getBoundingClientRect();
          const hitSecondLink = document.elementFromPoint(
            secondLinkRect.left + secondLinkRect.width / 2,
            secondLinkRect.top + secondLinkRect.height / 2
          );

          const hasBackdropGap = drawerRect.bottom < window.innerHeight - 24;
          const hitBackdrop = hasBackdropGap
            ? document.elementFromPoint(window.innerWidth / 2, drawerRect.bottom + 16)
            : null;

          return {
            expanded: toggle.getAttribute("aria-expanded"),
            htmlLocked: document.documentElement.classList.contains("nav-drawer-open"),
            bodyLocked: document.body.classList.contains("nav-drawer-open"),
            mainInert: main.inert,
            footerInert: footer.inert,
            scrollY: window.scrollY,
            navRect: { top: navRect.top, bottom: navRect.bottom, height: navRect.height },
            backdropRect: {
              top: backdropRect.top,
              bottom: backdropRect.bottom,
              width: backdropRect.width,
              height: backdropRect.height,
            },
            drawerRect: {
              top: drawerRect.top,
              bottom: drawerRect.bottom,
              width: drawerRect.width,
              height: drawerRect.height,
            },
            toggleHitOk: Boolean(hitToggle && (hitToggle === toggle || toggle.contains(hitToggle))),
            firstLinkHitOk: Boolean(hitFirstLink && (hitFirstLink === links[0] || links[0].contains(hitFirstLink))),
            secondLinkHitOk: Boolean(hitSecondLink && (hitSecondLink === links[1] || links[1].contains(hitSecondLink))),
            hasBackdropGap,
            backdropHitOk: !hasBackdropGap || hitBackdrop === backdrop,
            drawerScrollHeight: drawer.scrollHeight,
            drawerClientHeight: drawer.clientHeight,
            inlineStyles: [
              document.documentElement,
              document.body,
              nav,
              drawer,
              backdrop,
            ].filter((el) => el.hasAttribute("style")).length,
          };
        });

        const label = `${vp.name} @ scrollY=${beforeY}`;
        assert.equal(state.expanded, "true", `${label}: toggle should be aria-expanded="true"`);
        assert.equal(state.htmlLocked, true, `${label}: html.nav-drawer-open should be set`);
        assert.equal(state.bodyLocked, false, `${label}: body.nav-drawer-open must NOT be used`);
        assert.equal(state.mainInert, true, `${label}: <main> should be inert`);
        assert.equal(state.footerInert, true, `${label}: <footer> should be inert`);
        assert.equal(state.inlineStyles, 0, `${label}: no runtime inline style attributes allowed`);

        // Sticky header stays pinned at top
        assert.ok(Math.abs(state.navRect.top) <= 1, `${label}: .nav drifted to top=${state.navRect.top}`);
        assert.ok(
          Math.abs(state.navRect.height - 56) <= 1,
          `${label}: .nav height=${state.navRect.height}`
        );

        // Backdrop covers full viewport below navbar
        assert.ok(
          Math.abs(state.backdropRect.top - state.navRect.bottom) <= 1,
          `${label}: backdrop top=${state.backdropRect.top}, expected ${state.navRect.bottom}`
        );
        assert.ok(
          state.backdropRect.height >= vp.height - state.navRect.bottom - 2 &&
            state.backdropRect.height > 200,
          `${label}: backdrop height=${state.backdropRect.height} collapsed`
        );
        assert.ok(
          Math.abs(state.backdropRect.width - vp.width) <= 1,
          `${label}: backdrop width=${state.backdropRect.width}, expected ${vp.width}`
        );

        // Drawer sits right below navbar & fits viewport
        assert.ok(
          Math.abs(state.drawerRect.top - state.navRect.bottom) <= 1,
          `${label}: drawer top=${state.drawerRect.top}, expected ${state.navRect.bottom}`
        );
        assert.ok(
          state.drawerRect.height >= 150 && state.drawerRect.bottom <= vp.height + 1,
          `${label}: drawer rect invalid (${JSON.stringify(state.drawerRect)})`
        );

        // Hit-testing confirms interactive controls are clickable, not obscured
        assert.ok(state.toggleHitOk, `${label}: .nav-menu-toggle not hit-testable`);
        assert.ok(state.firstLinkHitOk, `${label}: first drawer link not hit-testable`);
        assert.ok(state.secondLinkHitOk, `${label}: second drawer link not hit-testable`);
        assert.ok(state.backdropHitOk, `${label}: backdrop below drawer not hit-testable`);

        // Scroll position preserved while open & background scroll is locked
        assert.ok(
          Math.abs(state.scrollY - beforeY) <= 2,
          `${label}: scrollY jumped from ${beforeY} to ${state.scrollY} on open`
        );
        const wheelDelta = beforeY >= maxScroll - 10 ? -300 : 300;
        await browser.wheel(
          vp.width / 2,
          Math.min(vp.height - 20, state.drawerRect.bottom + 10),
          wheelDelta
        );
        const afterWheelY = await browser.evalJs(() => window.scrollY);
        assert.ok(
          Math.abs(afterWheelY - beforeY) <= 2,
          `${label}: background page scrolled while drawer open (${beforeY} -> ${afterWheelY})`
        );

        // On short landscape (667x375), verify scrolling inside drawer brings Download CTA into view & clickable
        if (vp.landscape) {
          const ctaCheck = await browser.evalJs(() => {
            const drawer = document.getElementById("mobile-nav-drawer");
            drawer.scrollTop = drawer.scrollHeight;
            const cta = drawer.querySelector(".nav-mobile-download");
            const r = cta.getBoundingClientRect();
            const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
            return {
              top: r.top,
              bottom: r.bottom,
              height: r.height,
              hitOk: Boolean(hit && (hit === cta || cta.contains(hit))),
            };
          });
          assert.ok(
            ctaCheck.top >= 55 && ctaCheck.bottom <= vp.height + 1 && ctaCheck.hitOk,
            `${label}: landscape Download CTA unreachable after scrolling drawer (${JSON.stringify(ctaCheck)})`
          );
        }

        // Close drawer via toggle button & confirm scrollY preserved
        await browser.clickPoint(togglePos.x, togglePos.y);
        const closed = await browser.evalJs(() => ({
          expanded: document.querySelector(".nav-menu-toggle").getAttribute("aria-expanded"),
          hidden: document.getElementById("mobile-nav-drawer").hidden,
          htmlLocked: document.documentElement.classList.contains("nav-drawer-open"),
          mainInert: document.querySelector("main").inert,
          footerInert: document.querySelector("footer").inert,
          scrollY: window.scrollY,
        }));
        assert.equal(closed.expanded, "false", `${label}: toggle did not close`);
        assert.equal(closed.hidden, true, `${label}: drawer did not hide`);
        assert.equal(closed.htmlLocked, false, `${label}: html.nav-drawer-open not cleared`);
        assert.equal(closed.mainInert, false, `${label}: main.inert not cleared`);
        assert.equal(closed.footerInert, false, `${label}: footer.inert not cleared`);
        assert.ok(
          Math.abs(closed.scrollY - beforeY) <= 2,
          `${label}: scrollY jumped on close (${beforeY} -> ${closed.scrollY})`
        );
      }
    }

    assertCleanDiagnostics("mobile drawer scroll matrix");
  });

  it("handles keyboard focus trap, Escape, backdrop click, brand/download/same-route close, and 820px resize", async () => {
    browser.resetDiagnostics();
    await browser.setViewport(390, 844, { mobile: true });
    await browser.goto(`${server.baseUrl}/`);

    const openDrawer = async () => {
      const pos = await browser.evalJs(() => {
        const r = document.querySelector(".nav-menu-toggle").getBoundingClientRect();
        return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      });
      await browser.clickPoint(pos.x, pos.y);
    };

    // 1. Open -> focus enters drawer -> Tab stays trapped inside header + drawer -> Escape closes & restores focus
    await openDrawer();
    const initialFocusInDrawer = await browser.evalJs(() =>
      document.getElementById("mobile-nav-drawer").contains(document.activeElement)
    );
    assert.ok(initialFocusInDrawer, "Opening drawer should focus first link inside #mobile-nav-drawer");

    for (let i = 0; i < 14; i++) {
      await browser.pressKey("Tab");
      const trapped = await browser.evalJs(() => {
        const active = document.activeElement;
        const header = document.querySelector("header.nav");
        const drawer = document.getElementById("mobile-nav-drawer");
        return Boolean(active && (header.contains(active) || drawer.contains(active)));
      });
      assert.ok(trapped, `Tab step ${i + 1}: focus escaped header + drawer trap`);
    }

    await browser.pressKey("Escape");
    const afterEsc = await browser.evalJs(() => ({
      hidden: document.getElementById("mobile-nav-drawer").hidden,
      focusOnToggle: document.activeElement === document.querySelector(".nav-menu-toggle"),
    }));
    assert.equal(afterEsc.hidden, true, "Escape should close drawer");
    assert.equal(afterEsc.focusOnToggle, true, "Escape should restore focus to .nav-menu-toggle");

    // 2. Backdrop click closes drawer & restores focus to toggle
    await openDrawer();
    const backdropPt = await browser.evalJs(() => {
      const drawerRect = document.getElementById("mobile-nav-drawer").getBoundingClientRect();
      return { x: window.innerWidth / 2, y: drawerRect.bottom + 40 };
    });
    await browser.clickPoint(backdropPt.x, backdropPt.y);
    const afterBackdrop = await browser.evalJs(() => ({
      hidden: document.getElementById("mobile-nav-drawer").hidden,
      focusOnToggle: document.activeElement === document.querySelector(".nav-menu-toggle"),
    }));
    assert.equal(afterBackdrop.hidden, true, "Backdrop click should close drawer");
    assert.equal(
      afterBackdrop.focusOnToggle,
      true,
      "Backdrop click should restore focus to .nav-menu-toggle"
    );

    // 3. Same-route NavLink click ("Home" while on "/") closes drawer
    await openDrawer();
    const homeLinkPt = await browser.evalJs(() => {
      const r = document.querySelector("#mobile-nav-drawer .nav-mobile-link").getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    });
    await browser.clickPoint(homeLinkPt.x, homeLinkPt.y);
    assert.equal(
      await browser.evalJs(() => document.getElementById("mobile-nav-drawer").hidden),
      true,
      "Clicking same-route link should close drawer"
    );

    // 4. Clicking .brand while on "/" closes drawer
    await openDrawer();
    const brandPt = await browser.evalJs(() => {
      const r = document.querySelector("header.nav .brand").getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    });
    await browser.clickPoint(brandPt.x, brandPt.y);
    assert.equal(
      await browser.evalJs(() => document.getElementById("mobile-nav-drawer").hidden),
      true,
      "Clicking .brand should close drawer"
    );

    // 5. Clicking .nav-mobile-download closes drawer (prevent navigation so we stay on page)
    await openDrawer();
    const dlPt = await browser.evalJs(() => {
      const dl = document.querySelector(".nav-mobile-download");
      dl.addEventListener("click", (e) => e.preventDefault(), { once: true });
      const r = dl.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    });
    await browser.clickPoint(dlPt.x, dlPt.y);
    assert.equal(
      await browser.evalJs(() => document.getElementById("mobile-nav-drawer").hidden),
      true,
      "Clicking .nav-mobile-download should close drawer"
    );

    // 6. Resizing 390x844 -> 1024x768 while open auto-closes drawer and clears inert & scroll lock
    await openDrawer();
    await browser.setViewport(1024, 768, { mobile: false });
    const afterResize = await browser.evalJs(() => ({
      hidden: document.getElementById("mobile-nav-drawer").hidden,
      expanded: document.querySelector(".nav-menu-toggle").getAttribute("aria-expanded"),
      htmlLocked: document.documentElement.classList.contains("nav-drawer-open"),
      mainInert: document.querySelector("main").inert,
      footerInert: document.querySelector("footer").inert,
    }));
    assert.equal(afterResize.hidden, true, "Crossing 820px must auto-close drawer");
    assert.equal(afterResize.expanded, "false", "Crossing 820px must reset aria-expanded");
    assert.equal(afterResize.htmlLocked, false, "Crossing 820px must clear html.nav-drawer-open");
    assert.equal(afterResize.mainInert, false, "Crossing 820px must clear main.inert");
    assert.equal(afterResize.footerInert, false, "Crossing 820px must clear footer.inert");

    assertCleanDiagnostics("mobile drawer edge cases");
  });
});

describe("Headless Chrome E2E — All 6 Routes × 10 Viewports Responsive Matrix", () => {
  it("has zero horizontal overflow, unclipped navbar, horizontal footer brand, and >=44px mobile tap targets", async () => {
    browser.resetDiagnostics();

    for (const route of ALL_ROUTES) {
      await browser.goto(`${server.baseUrl}${route}`);

      for (const vp of MATRIX_VIEWPORTS) {
        await browser.setViewport(vp.width, vp.height, { mobile: vp.width <= 820 });

        const metrics = await browser.evalJs(() => {
          const w = window.innerWidth;
          const docOverflow = document.documentElement.scrollWidth - w;
          const bodyOverflow = document.body.scrollWidth - w;

          const header = document.querySelector("header.nav");
          const brand = header.querySelector(".brand");
          const navRight = header.querySelector(".nav-right");
          const toggle = header.querySelector(".nav-menu-toggle");
          const navDownload = navRight.querySelector(".pill-sm");

          const brandRect = brand.getBoundingClientRect();
          const rightRect = navRight.getBoundingClientRect();
          const toggleRect = toggle.getBoundingClientRect();
          const navDlRect = navDownload.getBoundingClientRect();

          const footerBrand = document.querySelector("footer .brand");
          const footerImg = footerBrand.querySelector("img").getBoundingClientRect();
          const footerSpan = footerBrand.querySelector("span").getBoundingClientRect();

          const smallTapTargets = [];
          const checkSelector = (sel) => {
            for (const el of document.querySelectorAll(sel)) {
              const st = getComputedStyle(el);
              if (st.display === "none" || st.visibility === "hidden" || el.offsetWidth === 0) continue;
              const r = el.getBoundingClientRect();
              if (r.height < 43.5) {
                smallTapTargets.push(`${sel} (${r.width.toFixed(1)}x${r.height.toFixed(1)})`);
              }
            }
          };
          if (w <= 820) {
            checkSelector(".nav-menu-toggle");
            checkSelector("header .nav-right .pill-sm");
            checkSelector(".filter-row .pill-sm");
            checkSelector(".code-card-head .pill-sm");
          }
          if (w <= 1024) {
            checkSelector(".docs-sidebar a");
          }

          return {
            w,
            docOverflow,
            bodyOverflow,
            navbarOverlap: brandRect.right > rightRect.left + 0.5,
            navbarClipped: rightRect.right > w + 0.5,
            toggleVisible: getComputedStyle(toggle).display !== "none",
            toggleSize: { w: toggleRect.width, h: toggleRect.height },
            navDlHeight: navDlRect.height,
            footerBrandHorizontal:
              footerSpan.left >= footerImg.right - 1 &&
              Math.abs(
                (footerImg.top + footerImg.bottom) / 2 - (footerSpan.top + footerSpan.bottom) / 2
              ) <= 10,
            smallTapTargets,
          };
        });

        const label = `${route} @ ${vp.name}`;
        assert.ok(metrics.docOverflow <= 0, `${label}: documentElement overflow by ${metrics.docOverflow}px`);
        assert.ok(metrics.bodyOverflow <= 0, `${label}: body overflow by ${metrics.bodyOverflow}px`);
        assert.equal(metrics.navbarOverlap, false, `${label}: navbar .brand overlaps .nav-right`);
        assert.equal(metrics.navbarClipped, false, `${label}: navbar .nav-right clips past viewport`);
        assert.equal(
          metrics.toggleVisible,
          vp.width <= 820,
          `${label}: hamburger visibility mismatch at ${vp.width}px`
        );
        assert.equal(
          metrics.footerBrandHorizontal,
          true,
          `${label}: footer .brand icon and text stacked vertically`
        );
        assert.deepEqual(
          metrics.smallTapTargets,
          [],
          `${label}: sub-44px mobile tap targets found`
        );
      }
    }

    assertCleanDiagnostics("responsive matrix");
  });
});

describe("Headless Chrome E2E — Interactive Widgets & Page Behaviors", () => {
  it("supports / Dark/Light studio toggle and 7-icon radiogroup ArrowRight/ArrowLeft keyboard navigation", async () => {
    browser.resetDiagnostics();
    await browser.setViewport(1280, 800, { mobile: false });
    await browser.goto(`${server.baseUrl}/`);

    const beforeSrc = await browser.evalJs(() => document.querySelector(".stage-frame .app-window-img").src);
    await browser.evalJs(() => {
      const btns = [...document.querySelectorAll(".segmented .seg-btn")];
      btns[1].click();
    });
    const afterLight = await browser.evalJs(() => {
      const btns = [...document.querySelectorAll(".segmented .seg-btn")];
      return {
        darkPressed: btns[0].getAttribute("aria-pressed"),
        lightPressed: btns[1].getAttribute("aria-pressed"),
        src: document.querySelector(".stage-frame .app-window-img").src,
      };
    });
    assert.equal(afterLight.darkPressed, "false");
    assert.equal(afterLight.lightPressed, "true");
    assert.notEqual(afterLight.src, beforeSrc, "Light toggle should swap studio screenshot");

    // 7-icon radiogroup keyboard navigation
    await browser.evalJs(() => {
      document.querySelector('.icon-strip [role="radio"]').focus();
    });
    await browser.pressKey("ArrowRight");
    const afterRight = await browser.evalJs(() => {
      const radios = [...document.querySelectorAll('.icon-strip [role="radio"]')];
      return {
        checkedIndex: radios.findIndex((r) => r.getAttribute("aria-checked") === "true"),
        focusedIndex: radios.indexOf(document.activeElement),
        tabIndices: radios.map((r) => r.tabIndex),
      };
    });
    assert.equal(afterRight.checkedIndex, 1, "ArrowRight should select second icon");
    assert.equal(afterRight.focusedIndex, 1, "ArrowRight should focus second icon");
    assert.equal(afterRight.tabIndices[1], 0);
    assert.equal(afterRight.tabIndices[0], -1);

    await browser.pressKey("ArrowLeft");
    const afterLeft = await browser.evalJs(() => {
      const radios = [...document.querySelectorAll('.icon-strip [role="radio"]')];
      return radios.findIndex((r) => r.getAttribute("aria-checked") === "true");
    });
    assert.equal(afterLeft, 0, "ArrowLeft should return to first icon");

    assertCleanDiagnostics("/ interactive widgets");
  });

  it("supports /compare category filter pills and stacked cards (<=820px) vs table (>820px)", async () => {
    browser.resetDiagnostics();
    await browser.setViewport(820, 1180, { mobile: true });
    await browser.goto(`${server.baseUrl}/compare`);

    const mobileMode = await browser.evalJs(() => ({
      tableDisplay: getComputedStyle(document.querySelector(".compare-table")).display,
      allCount: document.querySelectorAll(".compare-table tbody tr").length,
    }));
    assert.equal(mobileMode.tableDisplay, "block", "At 820px /compare should render stacked cards");
    assert.ok(mobileMode.allCount > 5, "Expected full comparison rows");

    await browser.evalJs(() => {
      document.querySelectorAll(".filter-row button")[1].click();
    });
    const filtered = await browser.evalJs(() => {
      const btns = [...document.querySelectorAll(".filter-row button")];
      return {
        secondPressed: btns[1].getAttribute("aria-pressed"),
        rowCount: document.querySelectorAll(".compare-table tbody tr").length,
      };
    });
    assert.equal(filtered.secondPressed, "true");
    assert.ok(filtered.rowCount > 0 && filtered.rowCount < mobileMode.allCount);

    await browser.setViewport(1024, 768, { mobile: false });
    const desktopDisplay = await browser.evalJs(
      () => getComputedStyle(document.querySelector(".compare-table")).display
    );
    assert.equal(desktopDisplay, "table", "At 1024px /compare should render desktop table");

    assertCleanDiagnostics("/compare widgets");
  });

  it("supports /agents WAI-ARIA tabs + keyboard ArrowRight and clean mobile header (no leading middot)", async () => {
    browser.resetDiagnostics();
    await browser.setViewport(390, 844, { mobile: true });
    await browser.goto(`${server.baseUrl}/agents`);

    const tabCheck = await browser.evalJs(() => {
      const tabs = [...document.querySelectorAll('[role="tab"]')];
      const panel = document.querySelector('[role="tabpanel"]');
      const modeEl = document.querySelector(".agents-page .guide-mode");
      const beforeContent = getComputedStyle(modeEl, "::before").content;
      return {
        tabCount: tabs.length,
        firstControls: tabs[0].getAttribute("aria-controls"),
        panelId: panel?.id,
        panelLabelledBy: panel?.getAttribute("aria-labelledby"),
        firstTabId: tabs[0].id,
        modeText: modeEl.textContent,
        beforeContent,
      };
    });
    assert.ok(tabCheck.tabCount >= 5);
    assert.equal(tabCheck.firstControls, tabCheck.panelId);
    assert.equal(tabCheck.panelLabelledBy, tabCheck.firstTabId);
    assert.ok(
      !tabCheck.modeText.trim().startsWith("·"),
      `Mobile .guide-mode text must not contain hardcoded leading middot ("${tabCheck.modeText}")`
    );
    assert.equal(
      tabCheck.beforeContent,
      "none",
      `Mobile (390px) .guide-mode::before should be none, got ${tabCheck.beforeContent}`
    );

    await browser.evalJs(() => document.querySelector('[role="tab"]').focus());
    await browser.pressKey("ArrowRight");
    const afterArrow = await browser.evalJs(() => {
      const tabs = [...document.querySelectorAll('[role="tab"]')];
      const panel = document.querySelector('[role="tabpanel"]');
      return {
        selectedIdx: tabs.findIndex((t) => t.getAttribute("aria-selected") === "true"),
        focusedIdx: tabs.indexOf(document.activeElement),
        panelId: panel?.id,
        expectedPanelId: tabs[1].getAttribute("aria-controls"),
      };
    });
    assert.equal(afterArrow.selectedIdx, 1, "ArrowRight should select second agent tab");
    assert.equal(afterArrow.focusedIdx, 1, "ArrowRight should focus second agent tab");
    assert.equal(afterArrow.panelId, afterArrow.expectedPanelId);

    assertCleanDiagnostics("/agents tabs");
  });

  it("scrolls /docs TOC anchor jumps cleanly below sticky navbar (rect.top >= 56)", async () => {
    browser.resetDiagnostics();
    for (const vp of [
      { name: "390x844", width: 390, height: 844 },
      { name: "1024x768", width: 1024, height: 768 },
    ]) {
      await browser.setViewport(vp.width, vp.height, { mobile: vp.width <= 820 });
      await browser.goto(`${server.baseUrl}/docs`);

      await browser.evalJs(() => {
        document.querySelector('.docs-sidebar a[href="#analog-studio"]').click();
      });

      const sectionTop = await browser.waitFor(
        () => {
          const r = document.getElementById("analog-studio").getBoundingClientRect();
          return r.top >= 56 && r.top <= 140 ? r.top : false;
        },
        [],
        { timeoutMs: 2500, label: `/docs #analog-studio anchor scroll @ ${vp.name}` }
      );
      assert.ok(
        sectionTop >= 56,
        `/docs @ ${vp.name}: #analog-studio clipped under sticky nav (top=${sectionTop})`
      );
    }

    assertCleanDiagnostics("/docs TOC anchor jump");
  });
});
