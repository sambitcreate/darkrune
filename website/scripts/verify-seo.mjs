import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import sharp from "sharp";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const distDir = path.join(websiteRoot, "dist");
const errors = [];

const ROUTES = [
  { file: "index.html", path: "/", indexable: true },
  { file: "docs.html", path: "/docs", indexable: true },
  { file: "compare.html", path: "/compare", indexable: true },
  { file: "agents.html", path: "/agents", indexable: true },
  { file: "changelog.html", path: "/changelog", indexable: true },
  { file: "404.html", path: "/404", indexable: false },
];

function escRegex(str) {
  return String(str).replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function meta(html, attrName, key) {
  const escapedKey = escRegex(key);
  const re = new RegExp(
    `<meta\\s+${attrName}\\s*=\\s*["']${escapedKey}["']\\s+content\\s*=\\s*(?:"([^"]*)"|'([^']*)')`,
    "i"
  );
  const re2 = new RegExp(
    `<meta\\s+content\\s*=\\s*(?:"([^"]*)"|'([^']*)')\\s+${attrName}\\s*=\\s*["']${escapedKey}["']`,
    "i"
  );
  const m1 = html.match(re);
  if (m1) return m1[1] ?? m1[2] ?? null;
  const m2 = html.match(re2);
  return m2 ? (m2[1] ?? m2[2] ?? null) : null;
}

function decode(str) {
  return String(str)
    .replaceAll("&amp;", "&")
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">");
}

function innerRoot(html) {
  const start = html.indexOf('<div id="root">');
  if (start === -1) return "";
  return html.slice(start + '<div id="root">'.length);
}

function textOf(html) {
  return html
    .replace(/<script[\s\S]*?<\/script>/gi, " ")
    .replace(/<style[\s\S]*?<\/style>/gi, " ")
    .replace(/<[^>]+>/g, " ")
    .replace(/&[a-z]+;/gi, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function jsonLdBlocks(html) {
  const blocks = [];
  const re = /<script\s+type=["']application\/ld\+json["'][^>]*>([\s\S]*?)<\/script>/gi;
  let m;
  while ((m = re.exec(html))) {
    blocks.push(m[1]);
  }
  return blocks;
}

function executableScripts(html) {
  const re = /<script\b([^>]*)>([\s\S]*?)<\/script>/gi;
  const bad = [];
  let m;
  while ((m = re.exec(html))) {
    const attrs = m[1] || "";
    const type = (attrs.match(/type=["']([^"']+)["']/) || [])[1] || "text/javascript";
    const src = (attrs.match(/src=["']([^"']+)["']/) || [])[1];
    if (type === "application/ld+json") continue;
    if (src && src.includes("static.cloudflareinsights.com/beacon.min.js")) continue;
    if (src === "https://umami.bitcreate.cloud/script.js") continue;
    if (src && (src.startsWith("/assets/") || src.startsWith("/src/"))) continue;
    if (src && src.includes("main.tsx")) continue;
    if (attrs.includes('type="module"') || attrs.includes("type='module'")) continue;
    bad.push({ attrs: attrs.trim(), src, type });
  }
  return bad;
}

const mediaManifest = JSON.parse(
  fs.readFileSync(path.join(websiteRoot, "src/data/media-manifest.json"), "utf8")
);
const expectedOgUrl = mediaManifest.og?.url;

const titles = new Set();
const descriptions = new Set();

for (const route of ROUTES) {
  const file = path.join(distDir, route.file);
  if (!fs.existsSync(file)) {
    errors.push(`Missing ${route.file}`);
    continue;
  }
  const html = fs.readFileSync(file, "utf8");
  const root = innerRoot(html);
  if (!root || !root.trim()) {
    errors.push(`${route.file}: empty #root`);
  }
  const h1s = (root.match(/<h1\b/gi) || []).length;
  if (h1s !== 1) errors.push(`${route.file}: expected exactly one <h1>, found ${h1s}`);

  const words = textOf(root).split(" ").filter(Boolean);
  if (route.indexable && words.length < 150) {
    errors.push(`${route.file}: expected >= 150 words in #root, found ${words.length}`);
  }

  const title = decode((html.match(/<title>([\s\S]*?)<\/title>/i) || [])[1] || "");
  const description = decode(meta(html, "name", "description") || "");
  if (!title) errors.push(`${route.file}: missing title`);
  if (title.length > 60) errors.push(`${route.file}: title is ${title.length} chars (>60)`);
  if (route.indexable) {
    if (description.length < 120 || description.length > 160) {
      errors.push(`${route.file}: description is ${description.length} chars (want 120-160)`);
    }
  }
  if (titles.has(title)) errors.push(`${route.file}: duplicate title "${title}"`);
  titles.add(title);
  if (description && descriptions.has(description)) {
    errors.push(`${route.file}: duplicate description`);
  }
  descriptions.add(description);

  const canonical =
    (html.match(/<link\s+rel=["']canonical["']\s+href=["']([^"']+)["']/i) ||
      html.match(/<link\s+href=["']([^"']+)["']\s+rel=["']canonical["']/i) ||
      [])[1] ?? null;
  const expectedCanonical =
    route.path === "/" ? "https://darkrune.app/" : `https://darkrune.app${route.path}`;
  if (route.indexable) {
    if (canonical !== expectedCanonical) {
      errors.push(`${route.file}: canonical is "${canonical}", expected "${expectedCanonical}"`);
    }
  } else if (canonical !== null) {
    errors.push(`${route.file}: noindex page should not emit rel="canonical" (found "${canonical}")`);
  }
  const ogUrl = meta(html, "property", "og:url");
  if (ogUrl !== expectedCanonical) {
    errors.push(`${route.file}: og:url is "${ogUrl}", expected "${expectedCanonical}"`);
  }

  // Verify complete Open Graph & Twitter/X social card tags
  const requiredSocial = [
    ["property", "og:type", "website"],
    ["property", "og:site_name", "Darkrune"],
    ["property", "og:locale", "en_US"],
    ["property", "og:title", null],
    ["property", "og:description", null],
    ["property", "og:image", expectedOgUrl],
    ["property", "og:image:secure_url", expectedOgUrl],
    ["property", "og:image:type", "image/jpeg"],
    ["property", "og:image:width", "1200"],
    ["property", "og:image:height", "630"],
    ["property", "og:image:alt", null],
    ["name", "twitter:card", "summary_large_image"],
    ["name", "twitter:url", expectedCanonical],
    ["name", "twitter:title", null],
    ["name", "twitter:description", null],
    ["name", "twitter:image", expectedOgUrl],
    ["name", "twitter:image:alt", null],
  ];
  for (const [attrName, key, expectedVal] of requiredSocial) {
    const val = meta(html, attrName, key);
    if (!val) {
      errors.push(`${route.file}: missing social tag ${attrName}="${key}"`);
    } else if (expectedVal && val !== expectedVal) {
      errors.push(`${route.file}: ${key} is "${val}", expected "${expectedVal}"`);
    }
  }

  const robots = (meta(html, "name", "robots") || "").toLowerCase();
  if (route.file === "404.html" && !robots.includes("noindex")) {
    errors.push("404.html missing noindex");
  }

  const ld = jsonLdBlocks(html);
  const parsed = [];
  for (const raw of ld) {
    try {
      parsed.push(JSON.parse(raw.replace(/\\u003c/g, "<")));
    } catch (err) {
      errors.push(`${route.file}: JSON-LD parse error: ${err.message}`);
    }
  }
  for (const block of parsed) {
    const walk = (node) => {
      if (!node || typeof node !== "object") return;
      for (const [k, v] of Object.entries(node)) {
        if (
          typeof v === "string" &&
          (k === "url" ||
            k === "item" ||
            k === "downloadUrl" ||
            k === "image" ||
            k === "license" ||
            k === "codeRepository") &&
          v.startsWith("/")
        ) {
          errors.push(`${route.file}: JSON-LD ${k} is not absolute: ${v}`);
        }
        if (Array.isArray(v)) v.forEach(walk);
        else if (v && typeof v === "object") walk(v);
      }
    };
    walk(block);
  }

  if (route.path === "/") {
    const software = parsed.find((b) => b["@type"] === "SoftwareApplication");
    if (!software) errors.push("index.html missing SoftwareApplication JSON-LD");
    else {
      if (software.offers?.price !== "0") {
        errors.push(`SoftwareApplication.offers.price is ${JSON.stringify(software.offers?.price)}`);
      }
      if (software.aggregateRating) {
        errors.push("SoftwareApplication must not include aggregateRating");
      }
      if (software.codeRepository) {
        errors.push("SoftwareApplication must not include SoftwareSourceCode-only codeRepository");
      }
    }
    if (!html.includes('rel="preload" as="image"')) {
      errors.push("index.html missing hero image preload hint");
    }
  } else if (route.indexable) {
    const webPage = parsed.find((b) => b["@type"] === "WebPage");
    const breadcrumb = parsed.find((b) => b["@type"] === "BreadcrumbList");
    if (!webPage) errors.push(`${route.file}: missing WebPage JSON-LD`);
    if (!breadcrumb) errors.push(`${route.file}: missing BreadcrumbList JSON-LD`);
  }

  if (/<style\b/i.test(html)) errors.push(`${route.file}: inline <style>`);
  if (/\sstyle\s*=\s*["']/i.test(html)) errors.push(`${route.file}: inline style=`);
  const badScripts = executableScripts(html);
  for (const s of badScripts) {
    errors.push(`${route.file}: unexpected executable <script> ${s.src || s.type || s.attrs}`);
  }
}

const sitemap = fs.readFileSync(path.join(distDir, "sitemap.xml"), "utf8");
const locs = [...sitemap.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1]);
const locToFile = {
  "https://darkrune.app/": "index.html",
  "https://darkrune.app/docs": "docs.html",
  "https://darkrune.app/compare": "compare.html",
  "https://darkrune.app/agents": "agents.html",
  "https://darkrune.app/changelog": "changelog.html",
};
for (const loc of locs) {
  const mapped = locToFile[loc];
  if (!mapped) errors.push(`sitemap loc ${loc} is not a known prerendered route`);
  else if (!fs.existsSync(path.join(distDir, mapped))) {
    errors.push(`sitemap loc ${loc} missing ${mapped}`);
  }
}
if (locs.some((l) => l.includes("404"))) errors.push("sitemap must not list 404");

const robotsTxt = fs.readFileSync(path.join(distDir, "robots.txt"), "utf8");
if (!robotsTxt.includes("https://darkrune.app/sitemap.xml")) {
  errors.push("robots.txt missing Sitemap: https://darkrune.app/sitemap.xml");
}
if (!/Disallow:\s*\/download/i.test(robotsTxt)) {
  errors.push("robots.txt missing Disallow: /download");
}

const llms = fs.readFileSync(path.join(distDir, "llms.txt"), "utf8");
if (!llms.startsWith("# ")) errors.push("llms.txt must start with '# '");
if (!llms.includes("http://127.0.0.1:37420/mcp")) {
  errors.push("llms.txt missing MCP agent connection invitation");
}
const llmsLinks = (llms.match(/https?:\/\/[^\s)]+/g) || []).length;
if (llmsLinks < 5) errors.push(`llms.txt needs >= 5 links, found ${llmsLinks}`);
if (!fs.existsSync(path.join(distDir, "llms-full.txt"))) {
  errors.push("missing llms-full.txt");
}

const ogMeta = await sharp(path.join(distDir, "og-image.jpg")).metadata();
if (ogMeta.width !== 1200 || ogMeta.height !== 630) {
  errors.push(`og-image.jpg is ${ogMeta.width}x${ogMeta.height}, expected 1200x630`);
}

const icoBuf = fs.readFileSync(path.join(distDir, "favicon.ico"));
if (icoBuf.length < 22 || icoBuf.readUInt16LE(0) !== 0 || icoBuf.readUInt16LE(2) !== 1) {
  errors.push("favicon.ico does not have a valid ICO header");
}

try {
  const manifest = JSON.parse(fs.readFileSync(path.join(distDir, "site.webmanifest"), "utf8"));
  if (!manifest.name || !Array.isArray(manifest.icons) || manifest.icons.length < 2) {
    errors.push("site.webmanifest missing name or icons");
  }
} catch (err) {
  errors.push(`site.webmanifest invalid JSON: ${err.message}`);
}

const rssXml = fs.readFileSync(path.join(distDir, "rss.xml"), "utf8");
if (!rssXml.includes('rel="self"') || !rssXml.includes("https://darkrune.app/rss.xml")) {
  errors.push("rss.xml missing atom:link self reference");
}

const comparisonSrc = fs.readFileSync(path.join(websiteRoot, "src/data/comparison.ts"), "utf8");
const checked = comparisonSrc.match(/export const COMPARISON_LAST_CHECKED = "([^"]*)"/);
if (!checked || !/^\d{4}-\d{2}-\d{2}$/.test(checked[1])) {
  errors.push(`COMPARISON_LAST_CHECKED must be YYYY-MM-DD, got "${checked?.[1] ?? ""}"`);
}
const compareHtml = fs.readFileSync(path.join(distDir, "compare.html"), "utf8");
if (!/Last checked/i.test(compareHtml)) {
  errors.push("compare.html missing Last checked line");
}

if (errors.length > 0) {
  console.error("[verify-seo] FAILED:\n" + errors.map((e) => `  - ${e}`).join("\n"));
  process.exit(1);
}

console.log(
  "[verify-seo] PASSED (prerendered HTML, unique head tags, JSON-LD, preload hint, sitemap, llms.txt & MCP invitation)."
);
