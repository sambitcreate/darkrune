import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const repoRoot = path.resolve(websiteRoot, "..");
const generatedPath = path.join(websiteRoot, "src/data/releases.generated.json");
const fallbackPath = path.join(websiteRoot, "src/data/releases.fallback.json");

const REPO = "sambitcreate/darkrune";
const API_URL = `https://api.github.com/repos/${REPO}/releases?per_page=30`;
const CACHE_TTL_MS = 15 * 60 * 1000;
const FORCE = process.argv.includes("--force") || process.env.CI === "true";

function isCacheFresh() {
  if (FORCE || !fs.existsSync(generatedPath)) return false;
  const stat = fs.statSync(generatedPath);
  return Date.now() - stat.mtimeMs < CACHE_TTL_MS;
}

function normalizeDigest(digest) {
  if (!digest || typeof digest !== "string") return null;
  const cleaned = digest.replace(/^sha256:/i, "").trim().toLowerCase();
  return /^[0-9a-f]{64}$/.test(cleaned) ? cleaned : null;
}

function normalizeRelease(raw) {
  const assets = Array.isArray(raw.assets) ? raw.assets : [];
  const dmg = assets.find((a) => a.name.endsWith("-macos-arm64.dmg")) ?? assets.find((a) => a.name.endsWith(".dmg")) ?? null;
  const zip = assets.find((a) => a.name.endsWith("-macos-arm64.zip")) ?? null;
  const tarball = assets.find((a) => a.name.endsWith("-macos-arm64.tar.gz")) ?? assets.find((a) => a.name.endsWith(".tar.gz")) ?? null;
  const checksums = assets.find((a) => a.name === "SHA256SUMS.txt") ?? null;

  const tag = String(raw.tag_name ?? "").trim();
  const version = tag.replace(/^v/, "");

  return {
    tag,
    version,
    name: String(raw.name || `Darkrune ${tag}`).trim(),
    publishedAt: raw.published_at || raw.created_at || new Date().toISOString(),
    prerelease: Boolean(raw.prerelease),
    htmlUrl: raw.html_url || `https://github.com/${REPO}/releases/tag/${tag}`,
    body: String(raw.body || "").trim(),
    assets: {
      dmg: dmg
        ? {
            name: dmg.name,
            url: dmg.browser_download_url,
            sizeBytes: Number(dmg.size || 0),
            sha256: normalizeDigest(dmg.digest),
          }
        : null,
      zip: zip
        ? {
            name: zip.name,
            url: zip.browser_download_url,
            sizeBytes: Number(zip.size || 0),
            sha256: normalizeDigest(zip.digest),
          }
        : null,
      tarball: tarball
        ? {
            name: tarball.name,
            url: tarball.browser_download_url,
            sizeBytes: Number(tarball.size || 0),
            sha256: normalizeDigest(tarball.digest),
          }
        : null,
      checksumsUrl: checksums ? checksums.browser_download_url : null,
    },
  };
}

function readCargoVersion() {
  try {
    const cargo = fs.readFileSync(path.join(repoRoot, "Cargo.toml"), "utf8");
    const match = cargo.match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/);
    return match ? match[1] : null;
  } catch {
    return null;
  }
}

async function main() {
  if (isCacheFresh()) {
    console.log("[sync-releases] Using fresh cached releases.generated.json (<15m old).");
    return;
  }

  const headers = {
    Accept: "application/vnd.github+json",
    "User-Agent": "darkrune-website-builder",
  };
  const token = process.env.GITHUB_TOKEN || process.env.GH_TOKEN;
  if (token) {
    headers.Authorization = `Bearer ${token}`;
  }

  try {
    const res = await fetch(API_URL, { headers });
    if (!res.ok) {
      throw new Error(`GitHub API HTTP ${res.status} ${res.statusText}`);
    }
    const rawList = await res.json();
    if (!Array.isArray(rawList) || rawList.length === 0) {
      throw new Error("GitHub API returned an empty release list");
    }

    const releases = rawList
      .filter((r) => !r.draft && r.tag_name)
      .map(normalizeRelease);

    const latestStable =
      releases.find((r) => !r.prerelease && r.assets.dmg) ??
      releases.find((r) => !r.prerelease) ??
      releases[0];

    if (!latestStable) {
      throw new Error("No non-draft releases found");
    }

    const payload = {
      source: "github-api",
      repo: REPO,
      fetchedAt: new Date().toISOString(),
      workspaceVersion: readCargoVersion() || latestStable.version,
      latestStableTag: latestStable.tag,
      releases,
    };

    fs.mkdirSync(path.dirname(generatedPath), { recursive: true });
    fs.writeFileSync(generatedPath, JSON.stringify(payload, null, 2) + "\n", "utf8");
    console.log(
      `[sync-releases] Synced ${releases.length} releases from GitHub API (latest stable: ${latestStable.tag}).`
    );
  } catch (err) {
    if (process.env.CI === "true") {
      console.error(`[sync-releases] FATAL in CI: ${err.message}`);
      process.exit(1);
    }
    if (!fs.existsSync(fallbackPath)) {
      console.error(`[sync-releases] Failed (${err.message}) and no fallback found at ${fallbackPath}`);
      process.exit(1);
    }
    const fallback = JSON.parse(fs.readFileSync(fallbackPath, "utf8"));
    fs.mkdirSync(path.dirname(generatedPath), { recursive: true });
    fs.writeFileSync(generatedPath, JSON.stringify(fallback, null, 2) + "\n", "utf8");
    console.warn(`[sync-releases] Offline/API fallback used (${err.message}).`);
  }
}

main();
