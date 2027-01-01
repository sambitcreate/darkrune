import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { describe, it } from "node:test";
import { DIST_DIR } from "./helpers/server.mjs";

const PRERENDERED_FILES = [
  "index.html",
  "docs.html",
  "compare.html",
  "agents.html",
  "changelog.html",
  "404.html",
];

function readDistHtml(filename) {
  const full = path.join(DIST_DIR, filename);
  assert.ok(fs.existsSync(full), `Missing prerendered file: dist/${filename} (run pnpm run build first)`);
  return fs.readFileSync(full, "utf8");
}

function getRootMarkup(html) {
  const marker = '<div id="root">';
  const start = html.indexOf(marker);
  assert.notEqual(start, -1, 'Missing <div id="root"> in prerendered HTML');
  const scriptIdx = html.indexOf("<script", start);
  return html.slice(start + marker.length, scriptIdx === -1 ? undefined : scriptIdx);
}

describe("Static SSR, A11y & Strict CSP invariants (dist/)", () => {
  it("keeps .nav-mobile-backdrop and #mobile-nav-drawer outside <header class=\"nav\"> on every route", () => {
    for (const file of PRERENDERED_FILES) {
      const root = getRootMarkup(readDistHtml(file));
      const headerMatch = root.match(/<header\b[^>]*class="[^"]*\bnav\b[^"]*"[^>]*>([\s\S]*?)<\/header>/i);
      assert.ok(headerMatch, `${file}: missing <header class="nav">`);
      const headerInner = headerMatch[1];

      assert.ok(
        !headerInner.includes("nav-mobile-backdrop"),
        `${file}: .nav-mobile-backdrop must NOT be nested inside <header class="nav"> (backdrop-filter traps fixed elements)`
      );
      assert.ok(
        !headerInner.includes('id="mobile-nav-drawer"') && !headerInner.includes("nav-mobile-drawer"),
        `${file}: #mobile-nav-drawer must NOT be nested inside <header class="nav"> (backdrop-filter traps fixed elements)`
      );

      // Both must still exist as siblings in the rendered tree
      assert.ok(root.includes("nav-mobile-backdrop"), `${file}: missing .nav-mobile-backdrop`);
      assert.ok(root.includes('id="mobile-nav-drawer"'), `${file}: missing #mobile-nav-drawer`);
      assert.ok(
        !/id="mobile-nav-drawer"[^>]*aria-modal=/i.test(root),
        `${file}: #mobile-nav-drawer must not set aria-modal while .nav-menu-toggle lives outside in <header>`
      );
    }
  });

  it("includes skip-to-content link targeting <main id=\"main-content\"> on every route", () => {
    for (const file of PRERENDERED_FILES) {
      const root = getRootMarkup(readDistHtml(file));
      const hasSkipLink =
        /<a\b(?=[^>]*\bhref="#main-content")(?=[^>]*\bclass="[^"]*\bskip-link\b[^"]*")[^>]*>/i.test(root);
      assert.ok(hasSkipLink, `${file}: missing <a href="#main-content" class="skip-link">`);

      const hasMainTarget =
        /<main\b(?=[^>]*\bid="main-content")(?=[^>]*\btabindex="-1")[^>]*>/i.test(root);
      assert.ok(hasMainTarget, `${file}: missing <main id="main-content" tabindex="-1">`);
    }
  });

  it("has valid sequential heading hierarchy (no skipped levels) on every route", () => {
    for (const file of PRERENDERED_FILES) {
      const root = getRootMarkup(readDistHtml(file));
      const headings = [...root.matchAll(/<h([1-6])\b[^>]*>([\s\S]*?)<\/h\1>/gi)].map((m) => ({
        level: Number(m[1]),
        text: m[2].replace(/<[^>]+>/g, "").replace(/\s+/g, " ").trim(),
      }));

      assert.ok(headings.length >= 1, `${file}: expected at least one heading`);
      const h1Count = headings.filter((h) => h.level === 1).length;
      assert.equal(h1Count, 1, `${file}: expected exactly one <h1>, found ${h1Count}`);
      assert.equal(
        headings[0].level,
        1,
        `${file}: first heading should be <h1>, found <h${headings[0].level}> ("${headings[0].text}")`
      );

      for (let i = 1; i < headings.length; i++) {
        const prev = headings[i - 1];
        const curr = headings[i];
        assert.ok(
          curr.level <= prev.level + 1,
          `${file}: skipped heading level H${prev.level} ("${prev.text}") -> H${curr.level} ("${curr.text}")`
        );
      }
    }
  });

  it("gives every <nav> landmark an accessible name on every route", () => {
    for (const file of PRERENDERED_FILES) {
      const root = getRootMarkup(readDistHtml(file));
      const navTags = [...root.matchAll(/<nav\b([^>]*)>/gi)];
      assert.ok(navTags.length >= 2, `${file}: expected at least 2 <nav> elements`);

      for (const [, attrs] of navTags) {
        const hasLabel =
          /\baria-label\s*=\s*"[^"]+"/i.test(attrs) ||
          /\baria-labelledby\s*=\s*"[^"]+"/i.test(attrs);
        assert.ok(hasLabel, `${file}: unlabeled <nav${attrs}> landmark`);
      }
    }
  });

  it("enforces strict CSP: zero inline <style> tags or style= attributes in HTML and valid _headers", () => {
    for (const file of PRERENDERED_FILES) {
      const html = readDistHtml(file);
      assert.ok(!/<style\b/i.test(html), `${file}: contains forbidden <style> tag`);
      assert.ok(!/\sstyle\s*=\s*["']/i.test(html), `${file}: contains forbidden inline style= attribute`);
    }

    const headersPath = path.join(DIST_DIR, "_headers");
    assert.ok(fs.existsSync(headersPath), "Missing dist/_headers");
    const headers = fs.readFileSync(headersPath, "utf8");
    assert.ok(headers.includes("style-src 'self'"), "_headers missing strict style-src 'self'");
    assert.ok(!headers.includes("unsafe-inline"), "_headers must not allow unsafe-inline");
    assert.ok(headers.includes("frame-ancestors 'none'"), "_headers missing frame-ancestors 'none'");
    assert.ok(headers.includes("X-Content-Type-Options: nosniff"), "_headers missing nosniff");
  });

  it("preserves explicit ARIA table roles on /compare for responsive display:block fallback", () => {
    const compareHtml = getRootMarkup(readDistHtml("compare.html"));
    for (const role of ["table", "rowgroup", "row", "columnheader", "rowheader", "cell"]) {
      assert.ok(
        compareHtml.includes(`role="${role}"`),
        `compare.html missing explicit role="${role}" needed for WebKit responsive table a11y`
      );
    }
  });

  it("locks scroll on html.nav-drawer-open (never body.nav-drawer-open) in built CSS", () => {
    const assetsDir = path.join(DIST_DIR, "assets");
    const cssFiles = fs.readdirSync(assetsDir).filter((f) => f.endsWith(".css"));
    assert.ok(cssFiles.length > 0, "Expected built CSS bundle in dist/assets/");

    const combinedCss = cssFiles
      .map((f) => fs.readFileSync(path.join(assetsDir, f), "utf8"))
      .join("\n");

    assert.ok(
      combinedCss.includes("html.nav-drawer-open"),
      "Built CSS must apply scroll lock to html.nav-drawer-open"
    );
    assert.ok(
      !combinedCss.includes("body.nav-drawer-open"),
      "Built CSS must NOT apply scroll lock to body.nav-drawer-open (unsticks sticky header under html { overflow-x: clip })"
    );
  });
});
