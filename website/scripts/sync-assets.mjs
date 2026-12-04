import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import sharp from "sharp";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const repoRoot = path.resolve(websiteRoot, "..");
// Emit into src/assets/generated/ so Vite content-hashes every image (/assets/<name>-<hash>.webp)
// and browsers/CDN never serve stale unhashed screenshots.
const mediaRoot = path.join(websiteRoot, "src/assets/generated");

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

async function convertIfNeeded(src, dest, transform, force = false) {
  if (!fs.existsSync(src)) {
    throw new Error(`Missing source asset: ${src}`);
  }
  const srcStat = fs.statSync(src);
  if (!force && fs.existsSync(dest) && fs.statSync(dest).mtimeMs >= srcStat.mtimeMs) {
    return false;
  }
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  await transform(sharp(src)).toFile(dest);
  return true;
}

/**
 * Removes Rune's headless `--chrome --snap` cyan debug bounding box around
 * the macOS traffic lights (x=13..95, y=15..44 perimeter) while preserving
 * the three traffic-light circles untouched. Samples each image's own
 * titlebar background so both Dark and Light studio screenshots stay exact.
 */
async function cleanDarkroomScreenshot(src, dest) {
  const { data, info } = await sharp(src)
    .resize({ width: 2048, withoutEnlargement: true })
    .ensureAlpha()
    .raw()
    .toBuffer({ resolveWithObject: true });

  const s = info.width / 1600;
  const px = (v) => Math.round(v * s);
  const sampleIdx = (px(10) * info.width + px(50)) * 4;
  const bgR = data[sampleIdx];
  const bgG = data[sampleIdx + 1];
  const bgB = data[sampleIdx + 2];
  const bgA = data[sampleIdx + 3];

  const fillRect = (x0, y0, x1, y1) => {
    const rx0 = Math.max(0, Math.floor(x0 * s));
    const ry0 = Math.max(0, Math.floor(y0 * s));
    const rx1 = Math.min(info.width - 1, Math.ceil(x1 * s));
    const ry1 = Math.min(info.height - 1, Math.ceil(y1 * s));
    for (let y = ry0; y <= ry1; y += 1) {
      for (let x = rx0; x <= rx1; x += 1) {
        const i = (y * info.width + x) * 4;
        data[i] = bgR;
        data[i + 1] = bgG;
        data[i + 2] = bgB;
        data[i + 3] = bgA;
      }
    }
  };

  // Erase only the 4 perimeter strokes of the debug box (dots live inside x=18..90, y=20..39 at 1600w)
  fillRect(13, 15, 95, 18); // top edge
  fillRect(13, 41, 95, 44); // bottom edge
  fillRect(13, 15, 16, 44); // left edge
  fillRect(92, 15, 95, 44); // right edge

  fs.mkdirSync(path.dirname(dest), { recursive: true });
  await sharp(data, {
    raw: { width: info.width, height: info.height, channels: 4 },
  })
    .webp({ quality: 96, smartSubsample: true, effort: 6 })
    .toFile(dest);
}

async function main() {
  const force = process.argv.includes("--force");
  let converted = 0;

  for (const name of DARKROOM_SHOTS) {
    const src = path.join(repoRoot, "docs/assets", `${name}.png`);
    const dest = path.join(mediaRoot, "darkroom", `${name}.webp`);
    const srcStat = fs.statSync(src);
    const needsBuild =
      force || !fs.existsSync(dest) || fs.statSync(dest).mtimeMs < srcStat.mtimeMs;
    if (needsBuild) {
      await cleanDarkroomScreenshot(src, dest);
      converted += 1;
    }
  }

  for (const name of DOCK_ICONS) {
    const src = path.join(repoRoot, "assets/icons/dock", `${name}.png`);
    const dest = path.join(mediaRoot, "icons", `${name}.webp`);
    const did = await convertIfNeeded(
      src,
      dest,
      (img) => img.resize({ width: 256, height: 256, fit: "contain" }).webp({ quality: 92, effort: 5 }),
      force
    );
    if (did) converted += 1;
  }

  // Generate crisp OG social card (1200x630) showcasing the cleaned landing hero screenshot
  const heroShotSrc = path.join(mediaRoot, "darkroom", "darkroom-default.webp");
  const ogDest = path.join(websiteRoot, "public/og-image.jpg");
  const shotW = 928;
  const shotH = 586;
  const shotLeft = Math.round((1200 - shotW) / 2);
  const shotTop = Math.round((630 - shotH) / 2);
  const cornerRadius = 12;

  const roundedMask = Buffer.from(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${shotW}" height="${shotH}"><rect x="0" y="0" width="${shotW}" height="${shotH}" rx="${cornerRadius}" ry="${cornerRadius}" fill="#fff"/></svg>`
  );

  const heroShotBuf = await sharp(heroShotSrc)
    .resize({ width: shotW, height: shotH, fit: "cover" })
    .ensureAlpha()
    .composite([{ input: roundedMask, blend: "dest-in" }])
    .png()
    .toBuffer();

  const ogBackdropSvg = Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="630" viewBox="0 0 1200 630">
    <defs>
      <radialGradient id="g1" cx="56%" cy="46%" r="58%">
        <stop offset="0%" stop-color="#D9A84E" stop-opacity="0.18" />
        <stop offset="100%" stop-color="#11100E" stop-opacity="0" />
      </radialGradient>
      <radialGradient id="g2" cx="25%" cy="30%" r="50%">
        <stop offset="0%" stop-color="#2244A2" stop-opacity="0.18" />
        <stop offset="100%" stop-color="#11100E" stop-opacity="0" />
      </radialGradient>
    </defs>
    <rect width="1200" height="630" fill="#11100E" />
    <rect width="1200" height="630" fill="url(#g1)" />
    <rect width="1200" height="630" fill="url(#g2)" />
  </svg>`);

  const ogBorderSvg = Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="630" viewBox="0 0 1200 630">
    <rect x="${shotLeft + 0.5}" y="${shotTop + 0.5}" width="${shotW - 1}" height="${shotH - 1}" rx="${cornerRadius}" ry="${cornerRadius}" fill="none" stroke="rgba(255,255,255,0.14)" stroke-width="1" />
  </svg>`);

  await sharp(ogBackdropSvg)
    .composite([
      { input: heroShotBuf, left: shotLeft, top: shotTop },
      { input: ogBorderSvg, left: 0, top: 0 },
    ])
    .jpeg({ quality: 92, mozjpeg: true })
    .toFile(ogDest);

  console.log(`[sync-assets] Ready (${converted} WebP assets updated + OG card built from hero screenshot).`);
}

main().catch((err) => {
  console.error("[sync-assets] Failed:", err);
  process.exit(1);
});
