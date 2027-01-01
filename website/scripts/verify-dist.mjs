import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const distDir = path.join(websiteRoot, "dist");
const generatedPath = path.join(websiteRoot, "src/data/releases.generated.json");
const mediaManifestPath = path.join(websiteRoot, "src/data/media-manifest.json");

const errors = [];

const REQUIRED = [
  "index.html",
  "docs.html",
  "compare.html",
  "agents.html",
  "changelog.html",
  "404.html",
  "favicon.ico",
  "favicon.png",
  "favicon-48.png",
  "favicon-192.png",
  "favicon-512.png",
  "site.webmanifest",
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

// Confirm CSP allows R2 media origin
const headers = fs.readFileSync(path.join(distDir, "_headers"), "utf8");
if (!headers.includes("https://media.darkrune.app")) {
  errors.push("_headers CSP missing https://media.darkrune.app in img-src");
}

// Confirm prerendered index.html serves screenshots & icons from content-hashed R2 URLs
const media = JSON.parse(fs.readFileSync(mediaManifestPath, "utf8"));
const indexHtml = fs.readFileSync(path.join(distDir, "index.html"), "utf8");
const requiredMediaUrls = [
  media.darkroom["darkroom-default"]?.url,
  media.darkroom["darkroom-color"]?.url,
  media.darkroom["darkroom-filmstrip"]?.url,
  media.icons["cobalt-ochre"]?.url,
];
for (const url of requiredMediaUrls) {
  if (!url || !indexHtml.includes(url)) {
    errors.push(`index.html missing expected R2 media URL: ${url}`);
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

console.log(
  "[verify-dist] PASSED (prerendered routes, R2 media.darkrune.app URLs, favicons, CSP headers, RSS, llms.txt & redirects verified)."
);
