import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import sharp from "sharp";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const generatedRoot = path.join(websiteRoot, "src/assets/generated");
const manifestPath = path.join(websiteRoot, "src/data/media-manifest.json");

const BUCKET = process.env.DARKRUNE_R2_BUCKET || "darkrune-media";
const BASE_URL = (process.env.DARKRUNE_MEDIA_BASE_URL || "https://media.darkrune.app").replace(/\/+$/, "");

const DARKROOM_SHOTS = [
  "darkroom-default",
  "darkroom-light",
  "darkroom-color",
  "darkroom-filmstrip",
  "darkroom-settings-dark",
  "darkroom-settings-light",
];

const DOCK_ICONS = [
  "cobalt-ochre",
  "carmine-sulfur",
  "viridian-persimmon",
  "aubergine-citron",
  "prussian-apricot",
  "sienna-cerulean",
  "charcoal-amber",
];

function sha256Hex(filePath) {
  return crypto.createHash("sha256").update(fs.readFileSync(filePath)).digest("hex");
}

function uploadObject(objectKey, filePath, contentType) {
  const cfBin = path.join(websiteRoot, "node_modules/.bin/cf");
  execFileSync(
    cfBin,
    [
      "r2",
      "objects",
      "put",
      objectKey,
      "--bucket-name",
      BUCKET,
      "--file",
      filePath,
      "--content-type",
      contentType,
      "--quiet",
    ],
    {
      cwd: websiteRoot,
      stdio: "inherit",
    }
  );
}

async function processAsset(category, name, filePath, contentType, existingEntry, force) {
  if (!fs.existsSync(filePath)) {
    throw new Error(`Missing generated media file: ${filePath}. Run 'pnpm run sync:assets' first.`);
  }
  const fullHash = sha256Hex(filePath);
  const shortHash = fullHash.slice(0, 10);
  const ext = path.extname(filePath).toLowerCase();
  const key = `${category}/${name}-${shortHash}${ext}`;
  const url = `${BASE_URL}/${key}`;
  const bytes = fs.statSync(filePath).size;
  const meta = await sharp(filePath).metadata();

  const unchanged = !force && existingEntry && existingEntry.sha256 === fullHash && existingEntry.key === key;
  if (!unchanged) {
    console.log(`[upload-r2] Uploading ${key} (${(bytes / 1024).toFixed(1)} KB, ${meta.width}x${meta.height})`);
    uploadObject(key, filePath, contentType);
  } else {
    console.log(`[upload-r2] Unchanged ${key}`);
  }

  return {
    key,
    url,
    sha256: fullHash,
    bytes,
    width: meta.width ?? 0,
    height: meta.height ?? 0,
    contentType,
  };
}

async function main() {
  const force = process.argv.includes("--force");

  // Ensure crisp generated assets are up to date before uploading.
  execFileSync(process.execPath, [path.join(__dirname, "sync-assets.mjs"), ...(force ? ["--force"] : [])], {
    cwd: websiteRoot,
    stdio: "inherit",
  });

  const existing = fs.existsSync(manifestPath) ? JSON.parse(fs.readFileSync(manifestPath, "utf8")) : {};

  const darkroom = {};
  for (const name of DARKROOM_SHOTS) {
    const filePath = path.join(generatedRoot, "darkroom", `${name}.webp`);
    darkroom[name] = await processAsset(
      "darkroom",
      name,
      filePath,
      "image/webp",
      existing.darkroom?.[name],
      force
    );
  }

  const icons = {};
  for (const name of DOCK_ICONS) {
    const filePath = path.join(generatedRoot, "icons", `${name}.webp`);
    icons[name] = await processAsset("icons", name, filePath, "image/webp", existing.icons?.[name], force);
  }

  const ogFile = path.join(websiteRoot, "public/og-image.jpg");
  const og = await processAsset("og", "og-image", ogFile, "image/jpeg", existing.og, force);

  const manifest = {
    bucket: BUCKET,
    baseUrl: BASE_URL,
    darkroom,
    icons,
    og,
  };

  fs.mkdirSync(path.dirname(manifestPath), { recursive: true });
  fs.writeFileSync(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);
  console.log(`[upload-r2] Wrote ${path.relative(websiteRoot, manifestPath)} (${DARKROOM_SHOTS.length} screenshots, ${DOCK_ICONS.length} icons, 1 OG card).`);
}

main().catch((err) => {
  console.error("[upload-r2] Failed:", err);
  process.exit(1);
});
