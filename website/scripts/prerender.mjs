import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const distDir = path.join(websiteRoot, "dist");
const ssrDir = path.join(websiteRoot, "dist-ssr");
const templatePath = path.join(distDir, "index.html");

if (!fs.existsSync(templatePath)) {
  console.error("[prerender] Missing dist/index.html — run vite build first");
  process.exit(1);
}

const ssrFile = ["entry-server.js", "entry-server.mjs"]
  .map((name) => path.join(ssrDir, name))
  .find((p) => fs.existsSync(p));
if (!ssrFile) {
  console.error("[prerender] Missing dist-ssr/entry-server.js");
  process.exit(1);
}

const {
  render,
  PRERENDER_ROUTES,
  robotsContent,
  OG_IMAGE_URL,
  OG_IMAGE_ALT,
  OG_IMAGE_WIDTH,
  OG_IMAGE_HEIGHT,
  OG_IMAGE_TYPE,
} = await import(pathToFileURL(ssrFile).href);

function escAttr(str) {
  return String(str)
    .replaceAll("&", "&amp;")
    .replaceAll('"', "&quot;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;");
}

function escRegex(str) {
  return String(str).replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function upsertMeta(html, attr, key, content) {
  const escapedKey = escRegex(key);
  const re = new RegExp(
    `<meta\\s+${attr}\\s*=\\s*["']${escapedKey}["']\\s+content\\s*=\\s*(?:"[^"]*"|'[^']*')\\s*\\/?>`,
    "i"
  );
  const tag = `<meta ${attr}="${key}" content="${escAttr(content)}" />`;
  if (re.test(html)) return html.replace(re, tag);
  return html.replace("</head>", `    ${tag}\n  </head>`);
}

function upsertTitle(html, title) {
  if (/<title>[\s\S]*?<\/title>/i.test(html)) {
    return html.replace(/<title>[\s\S]*?<\/title>/i, `<title>${escAttr(title)}</title>`);
  }
  return html.replace("</head>", `    <title>${escAttr(title)}</title>\n  </head>`);
}

function upsertCanonical(html, href) {
  const re = /<link\s+rel=["']canonical["'][^>]*>/i;
  const tag = `<link rel="canonical" href="${escAttr(href)}" />`;
  if (re.test(html)) return html.replace(re, tag);
  return html.replace("</head>", `    ${tag}\n  </head>`);
}

function removeCanonical(html) {
  return html.replace(/[ \t]*<link\s+rel=["']canonical["'][^>]*>\r?\n?/i, "");
}

function stripJsonLd(html) {
  return html.replace(
    /<script\s+type=["']application\/ld\+json["'][^>]*>[\s\S]*?<\/script>/gi,
    ""
  );
}

function injectJsonLd(html, blocks) {
  const scripts = blocks
    .map((block) => {
      const json = JSON.stringify(block).replaceAll("<", "\\u003c");
      return `    <script type="application/ld+json" data-seo="jsonld">${json}</script>`;
    })
    .join("\n");
  if (!scripts) return html;
  return html.replace("</head>", `${scripts}\n  </head>`);
}

function injectBeacon(html, token) {
  if (!token) return html;
  const tag = `    <script defer src="https://static.cloudflareinsights.com/beacon.min.js" data-cf-beacon='{"token":"${token}"}'></script>`;
  return html.replace("</head>", `${tag}\n  </head>`);
}

function injectHeroPreload(html, markup) {
  const match = markup.match(/src="((?:https:\/\/media\.darkrune\.app\/darkroom|\/assets)\/darkroom-default-[^"]+\.webp)"/);
  if (!match) return html;
  const tag = `    <link rel="preload" as="image" href="${escAttr(match[1])}" type="image/webp" fetchpriority="high" />`;
  return html.replace("</head>", `${tag}\n  </head>`);
}

function injectRoot(html, markup) {
  if (!/<div id="root"><\/div>/.test(html)) {
    throw new Error('Template is missing empty <div id="root"></div>');
  }
  return html.replace('<div id="root"></div>', () => `<div id="root">${markup}</div>`);
}

const template = fs.readFileSync(templatePath, "utf8");
const siteConfig = fs.readFileSync(path.join(websiteRoot, "src/seo/site.config.ts"), "utf8");
const tokenMatch = siteConfig.match(/cloudflareAnalyticsToken\s*=\s*"([^"]*)"/);
const analyticsToken = tokenMatch ? tokenMatch[1] : "";

for (const route of PRERENDER_ROUTES) {
  const { html: markup, seo, canonical, jsonLd } = render(route.pathname);
  let page = template;
  page = upsertTitle(page, seo.title);
  page = upsertMeta(page, "name", "description", seo.description);
  page = upsertMeta(page, "name", "robots", robotsContent(seo));
  page = seo.noindex ? removeCanonical(page) : upsertCanonical(page, canonical);
  page = upsertMeta(page, "property", "og:title", seo.ogTitle);
  page = upsertMeta(page, "property", "og:description", seo.ogDescription);
  page = upsertMeta(page, "property", "og:url", canonical);
  page = upsertMeta(page, "property", "og:image", OG_IMAGE_URL);
  page = upsertMeta(page, "property", "og:image:secure_url", OG_IMAGE_URL);
  page = upsertMeta(page, "property", "og:image:type", OG_IMAGE_TYPE);
  page = upsertMeta(page, "property", "og:image:width", String(OG_IMAGE_WIDTH));
  page = upsertMeta(page, "property", "og:image:height", String(OG_IMAGE_HEIGHT));
  page = upsertMeta(page, "property", "og:image:alt", OG_IMAGE_ALT);
  page = upsertMeta(page, "name", "twitter:url", canonical);
  page = upsertMeta(page, "name", "twitter:title", seo.ogTitle);
  page = upsertMeta(page, "name", "twitter:description", seo.ogDescription);
  page = upsertMeta(page, "name", "twitter:image", OG_IMAGE_URL);
  page = upsertMeta(page, "name", "twitter:image:alt", OG_IMAGE_ALT);
  page = stripJsonLd(page);
  page = injectJsonLd(page, jsonLd);
  if (route.pathname === "/") page = injectHeroPreload(page, markup);
  page = injectBeacon(page, analyticsToken);
  page = injectRoot(page, markup);
  fs.writeFileSync(path.join(distDir, route.outFile), page, "utf8");
  console.log(`[prerender] ${route.pathname} -> dist/${route.outFile}`);
}

console.log("[prerender] Wrote static HTML for every public route plus 404.html.");
