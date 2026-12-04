import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const distDir = path.join(websiteRoot, "dist");
const generatedPath = path.join(websiteRoot, "src/data/releases.generated.json");

const errors = [];

const REQUIRED = [
  "index.html",
  "docs.html",
  "compare.html",
  "agents.html",
  "changelog.html",
  "404.html",
  "favicon.png",
  "favicon-48.png",
  "favicon-192.png",
  "og-image.jpg",
  "robots.txt",
  "rss.xml",
  "sitemap.xml",
  "llms.txt",
  "llms-full.txt",
  "_headers",
  "_redirects",
];

for (const rel of REQUIRED) {
  if (!fs.existsSync(path.join(distDir, rel))) {
    errors.push(`Missing required dist file: ${rel}`);
  }
}

// Confirm content-hashed screenshot and icon assets exist in dist/assets/
const assetsDir = path.join(distDir, "assets");
const assetFiles = fs.existsSync(assetsDir) ? fs.readdirSync(assetsDir) : [];
const requiredPrefixes = [
  "darkroom-default-",
  "darkroom-light-",
  "darkroom-color-",
  "darkroom-filmstrip-",
  "cobalt-ochre-",
];
for (const prefix of requiredPrefixes) {
  if (!assetFiles.some((f) => f.startsWith(prefix) && f.endsWith(".webp"))) {
    errors.push(`Missing content-hashed WebP asset matching dist/assets/${prefix}*.webp`);
  }
}

const data = JSON.parse(fs.readFileSync(generatedPath, "utf8"));
const latest = data.releases.find((r) => r.tag === data.latestStableTag);
if (!latest?.assets?.dmg?.url) {
  errors.push("Missing latest stable DMG URL in releases.generated.json");
}

for (const name of [
  "index.html",
  "docs.html",
  "compare.html",
  "agents.html",
  "changelog.html",
  "404.html",
]) {
  const html = fs.readFileSync(path.join(distDir, name), "utf8");
  if (/<style\b/i.test(html)) errors.push(`${name} contains inline <style> tag`);
  if (/\sstyle\s*=\s*["']/i.test(html)) errors.push(`${name} contains inline style attribute`);
}

if (errors.length > 0) {
  console.error("[verify-dist] FAILED:\n" + errors.map((e) => `  - ${e}`).join("\n"));
  process.exit(1);
}

console.log("[verify-dist] PASSED (prerendered routes, hashed Retina WebPs, favicons, CSP headers, RSS, llms.txt & redirects verified).");
