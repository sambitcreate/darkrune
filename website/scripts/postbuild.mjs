import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import sharp from "sharp";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const repoRoot = path.resolve(websiteRoot, "..");
const distDir = path.join(websiteRoot, "dist");
const generatedPath = path.join(websiteRoot, "src/data/releases.generated.json");

if (!fs.existsSync(generatedPath) || !fs.existsSync(distDir)) {
  console.error("[postbuild] Missing releases.generated.json or dist/");
  process.exit(1);
}

const data = JSON.parse(fs.readFileSync(generatedPath, "utf8"));
const latest = data.releases.find((r) => r.tag === data.latestStableTag) ?? data.releases[0];
const dmgUrl =
  latest?.assets?.dmg?.url ??
  `https://github.com/sambitcreate/darkrune/releases/tag/${latest?.tag ?? "v0.5.1"}`;

// 1. Write _redirects into dist/ (never dirties git)
const redirects = [
  `# Auto-generated from latest stable release (${latest?.tag ?? "unknown"})`,
  `/download        ${dmgUrl} 302`,
  `/download/macos  ${dmgUrl} 302`,
  `/releases        /changelog 301`,
  `/github          https://github.com/sambitcreate/darkrune 302`,
  "",
].join("\n");
fs.writeFileSync(path.join(distDir, "_redirects"), redirects, "utf8");

// 2. Generate favicon.png in dist/ from the REAL app icon (0 PNGs committed to git)
const realIcon = path.join(repoRoot, "assets/icons/dock/cobalt-ochre.png");
await sharp(realIcon).resize(180, 180).png().toFile(path.join(distDir, "favicon.png"));

// 3. Write RSS feed
function escXml(str) {
  return String(str)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

const rssItems = data.releases
  .map(
    (rel) => `    <item>
      <title>${escXml(`Darkrune ${rel.tag}`)}</title>
      <link>https://darkrune.app/changelog#${escXml(rel.tag)}</link>
      <guid>https://darkrune.app/changelog#${escXml(rel.tag)}</guid>
      <pubDate>${new Date(rel.publishedAt).toUTCString()}</pubDate>
      <description>${escXml(rel.name)}</description>
    </item>`
  )
  .join("\n");

const rssXml = `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Darkrune Changelog</title>
    <link>https://darkrune.app/changelog</link>
    <description>macOS releases and updates for Darkrune.</description>
    <language>en-us</language>
${rssItems}
  </channel>
</rss>
`;
fs.writeFileSync(path.join(distDir, "rss.xml"), rssXml, "utf8");

// 4. Write sitemap.xml
const routes = ["/", "/docs", "/compare", "/agents", "/changelog"];
const sitemapXml = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${routes
  .map(
    (r) => `  <url>
    <loc>https://darkrune.app${r}</loc>
  </url>`
  )
  .join("\n")}
</urlset>
`;
fs.writeFileSync(path.join(distDir, "sitemap.xml"), sitemapXml, "utf8");

console.log(`[postbuild] Wrote dist/_redirects, dist/favicon.png, dist/rss.xml, dist/sitemap.xml (latest: ${latest.tag}).`);
