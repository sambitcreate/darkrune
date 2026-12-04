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
await sharp(realIcon).resize(48, 48).png().toFile(path.join(distDir, "favicon-48.png"));
await sharp(realIcon).resize(192, 192).png().toFile(path.join(distDir, "favicon-192.png"));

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

// 4. Write sitemap.xml (lastmod only for /changelog, from latest stable publish date)
const changelogLastmod = latest?.publishedAt ? String(latest.publishedAt).slice(0, 10) : "";
const sitemapRoutes = [
  { path: "/", lastmod: "" },
  { path: "/docs", lastmod: "" },
  { path: "/compare", lastmod: "" },
  { path: "/agents", lastmod: "" },
  { path: "/changelog", lastmod: changelogLastmod },
];
const sitemapXml = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${sitemapRoutes
  .map((r) => {
    const lastmod = r.lastmod ? `\n    <lastmod>${escXml(r.lastmod)}</lastmod>` : "";
    return `  <url>
    <loc>https://darkrune.app${r.path === "/" ? "/" : r.path}</loc>${lastmod}
  </url>`;
  })
  .join("\n")}
</urlset>
`;
fs.writeFileSync(path.join(distDir, "sitemap.xml"), sitemapXml, "utf8");

// 5. llms.txt + llms-full.txt from app facts and release data
const facts = JSON.parse(
  fs.readFileSync(path.join(websiteRoot, "src/data/app-facts.json"), "utf8")
);
const brew = "brew install --cask sambitcreate/tap/darkrune";
const appcast = "https://sambitcreate.github.io/darkrune/appcast.xml";
const repo = "https://github.com/sambitcreate/darkrune";
const summary = `Darkrune is a free, open-source (MIT) RAW photo editor for Apple Silicon Macs (macOS ${facts.minMacOS}), built in Rust with a Metal GPU pipeline. Studio color, ${facts.builtinLooksCount} Analog Looks, on-device AI masking, a localhost MCP server, and the dr CLI.`;

const llmsTxt = `# Darkrune

> ${summary}

## Site

- [Home](https://darkrune.app/)
- [Docs](https://darkrune.app/docs)
- [Compare](https://darkrune.app/compare)
- [Agents](https://darkrune.app/agents)
- [Changelog](https://darkrune.app/changelog)

## Project

- [GitHub repository](${repo})
- [GitHub Releases](${repo}/releases)
- Homebrew cask: \`${brew}\`
- [Sparkle appcast](${appcast})
`;

const llmsFull = `# Darkrune

> ${summary}

## Site

- [Home](https://darkrune.app/)
- [Docs](https://darkrune.app/docs)
- [Compare](https://darkrune.app/compare)
- [Agents](https://darkrune.app/agents)
- [Changelog](https://darkrune.app/changelog)

## Install

- Download the latest signed DMG: https://darkrune.app/download/macos
- Homebrew: \`${brew}\`
- Sparkle checks for updates daily (${appcast}). Approve an update when prompted, or use Darkrune > Check for Updates…. Disable checks with \`DARKRUNE_DISABLE_UPDATER=1\`.
- Latest stable: ${latest?.tag ?? facts.workspaceVersion}${
  latest?.assets?.dmg?.sizeBytes
    ? ` (${(latest.assets.dmg.sizeBytes / 1e6).toFixed(1)} MB)`
    : ""
}

## App facts

- License: MIT
- Minimum macOS: ${facts.minMacOS} (Apple Silicon)
- Workspace version: ${facts.workspaceVersion}
- Built-in Analog Looks: ${facts.builtinLooksCount}
- Camera profiles: ${facts.cameraProfilesCount}
- Dock icons: ${facts.dockIcons.length} (${facts.dockIcons.join(", ")})
- dr CLI commands: ${facts.cliCommandCount}
- MCP tools (${facts.mcpTools.length}): ${facts.mcpTools.join(", ")}
- MCP resources (${facts.mcpResources.length}): ${facts.mcpResources.join(", ")}

## Project links

- ${repo}
- ${repo}/releases
- ${appcast}
`;

fs.writeFileSync(path.join(distDir, "llms.txt"), llmsTxt, "utf8");
fs.writeFileSync(path.join(distDir, "llms-full.txt"), llmsFull, "utf8");

console.log(
  `[postbuild] Wrote dist/_redirects, favicons, dist/rss.xml, dist/sitemap.xml, dist/llms.txt (latest: ${latest.tag}).`
);
