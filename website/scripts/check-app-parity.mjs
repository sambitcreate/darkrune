import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const repoRoot = path.resolve(websiteRoot, "..");

const factsPath = path.join(websiteRoot, "src/data/app-facts.json");
const facts = JSON.parse(fs.readFileSync(factsPath, "utf8"));

const mismatches = [];

function walkRs(dir, list = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walkRs(full, list);
    else if (entry.name.endsWith(".rs")) list.push(full);
  }
  return list;
}

function diffSets(label, actualArr, expectedArr) {
  const actual = [...new Set(actualArr)].sort();
  const expected = [...new Set(expectedArr)].sort();
  const added = actual.filter((x) => !expected.includes(x));
  const removed = expected.filter((x) => !actual.includes(x));
  if (added.length > 0 || removed.length > 0) {
    const parts = [];
    if (added.length) parts.push(`added in app: [${added.join(", ")}]`);
    if (removed.length) parts.push(`removed from app: [${removed.join(", ")}]`);
    mismatches.push(`${label} drifted — ${parts.join("; ")}`);
  }
}

// 1. Cargo.toml workspace version
const cargoToml = fs.readFileSync(path.join(repoRoot, "Cargo.toml"), "utf8");
const verMatch = cargoToml.match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/);
const actualVersion = verMatch ? verMatch[1] : null;
if (actualVersion !== facts.workspaceVersion) {
  mismatches.push(
    `Cargo.toml workspace version is "${actualVersion}", but website/src/data/app-facts.json has "${facts.workspaceVersion}"`
  );
}

// 1b. Minimum macOS version (scripts/package_macos.sh LSMinimumSystemVersion)
const packageMacos = fs.readFileSync(path.join(repoRoot, "scripts/package_macos.sh"), "utf8");
const minSys = packageMacos.match(/<key>LSMinimumSystemVersion<\/key>\s*<string>([^<]+)<\/string>/);
const plistMajor = minSys ? minSys[1].split(".")[0] : null;
const expectedMinMacOS = plistMajor ? `${plistMajor}+` : null;
if (!facts.minMacOS) {
  mismatches.push("website/src/data/app-facts.json is missing minMacOS");
} else if (expectedMinMacOS && facts.minMacOS !== expectedMinMacOS) {
  mismatches.push(
    `scripts/package_macos.sh LSMinimumSystemVersion is "${minSys[1]}" (expected minMacOS "${expectedMinMacOS}"), but app-facts.json has "${facts.minMacOS}"`
  );
}

// 2. MCP Tools registered in crates/mcp/src/
const mcpFiles = walkRs(path.join(repoRoot, "crates/mcp/src"));
const mcpSrc = mcpFiles.map((f) => fs.readFileSync(f, "utf8")).join("\n");
const actualTools = [...mcpSrc.matchAll(/"(darkrune_[a-z0-9_]+)"/g)].map((m) => m[1]);
diffSets("MCP tools (crates/mcp)", actualTools, facts.mcpTools);

// 3. MCP Resources registered in crates/mcp/src/
const actualResources = [...mcpSrc.matchAll(/"(darkrune:\/\/[a-z0-9_/-]+)"/g)].map((m) => m[1]);
diffSets("MCP resources (crates/mcp)", actualResources, facts.mcpResources);

// 4. dr CLI top-level subcommands (enum Command in crates/cli/src/)
const cliFiles = walkRs(path.join(repoRoot, "crates/cli/src"));
const cliSrc = cliFiles.map((f) => fs.readFileSync(f, "utf8")).join("\n");
const cmdEnumMatch = cliSrc.match(/enum\s+Command\s*\{([\s\S]*?)\n\}/);
if (cmdEnumMatch) {
  const variants = [];
  let braceLevel = 0;
  for (const line of cmdEnumMatch[1].split("\n")) {
    const trimmed = line.trim();
    if (braceLevel === 0 && /^[A-Z][A-Za-z0-9_]*(\s*[\({,]|\s*$)/.test(trimmed)) {
      variants.push(trimmed.match(/^([A-Z][A-Za-z0-9_]*)/)[1]);
    }
    for (const ch of line) {
      if (ch === "{") braceLevel += 1;
      else if (ch === "}") braceLevel -= 1;
    }
  }
  if (variants.length !== facts.cliCommandCount) {
    mismatches.push(
      `dr CLI Command enum has ${variants.length} subcommands (${variants.join(", ")}), but app-facts.json expects ${facts.cliCommandCount}`
    );
  }
}

// 5. Built-in Analog Looks (inside fn build_builtin_looks() in crates/core/src/looks.rs)
const looksRs = fs.readFileSync(path.join(repoRoot, "crates/core/src/looks.rs"), "utf8");
const builtinLooksSlice = looksRs.slice(looksRs.indexOf("fn build_builtin_looks()"));
const lookCount = (builtinLooksSlice.match(/schema_version:\s*LOOK_SCHEMA_VERSION/g) || []).length;
if (lookCount !== facts.builtinLooksCount) {
  mismatches.push(
    `crates/core/src/looks.rs defines ${lookCount} built-in Looks, but app-facts.json expects ${facts.builtinLooksCount}`
  );
}

// 6. Built-in Camera Profiles (crates/core/src/profiles.rs)
const profilesRs = fs.readFileSync(path.join(repoRoot, "crates/core/src/profiles.rs"), "utf8");
const profileBlockMatch = profilesRs.match(/pub const BUILTIN_PROFILES[\s\S]*?\];/);
if (profileBlockMatch) {
  const profileCount = (profileBlockMatch[0].match(/id:\s*"[^"]+"/g) || []).length;
  if (profileCount !== facts.cameraProfilesCount) {
    mismatches.push(
      `crates/core/src/profiles.rs defines ${profileCount} camera profiles, but app-facts.json expects ${facts.cameraProfilesCount}`
    );
  }
}

// 7. V11 Dock Icons (assets/icons/dock/*.png) & website/src/data/icons.ts
const actualIcons = fs
  .readdirSync(path.join(repoRoot, "assets/icons/dock"))
  .filter((f) => f.endsWith(".png"))
  .map((f) => f.replace(/\.png$/, ""));
diffSets("Dock icons (assets/icons/dock)", actualIcons, facts.dockIcons);

const iconsTs = fs.readFileSync(path.join(websiteRoot, "src/data/icons.ts"), "utf8");
const websiteIcons = [...iconsTs.matchAll(/id:\s*"([^"]+)"/g)].map((m) => m[1]);
diffSets("Dock icons (website/src/data/icons.ts)", actualIcons, websiteIcons);

// 8. Darkroom screenshots (docs/assets/darkroom-*.png)
const actualShots = fs
  .readdirSync(path.join(repoRoot, "docs/assets"))
  .filter((f) => f.startsWith("darkroom-") && f.endsWith(".png"))
  .map((f) => f.replace(/\.png$/, ""));
diffSets("Darkroom screenshots (docs/assets)", actualShots, facts.screenshots);

// 9. R2 Media Manifest parity (website/src/data/media-manifest.json)
const mediaManifestPath = path.join(websiteRoot, "src/data/media-manifest.json");
if (!fs.existsSync(mediaManifestPath)) {
  mismatches.push("Missing website/src/data/media-manifest.json (run pnpm run upload:r2)");
} else {
  const media = JSON.parse(fs.readFileSync(mediaManifestPath, "utf8"));
  diffSets("R2 media-manifest darkroom shots", actualShots, Object.keys(media.darkroom ?? {}));
  diffSets("R2 media-manifest dock icons", actualIcons, Object.keys(media.icons ?? {}));
  if (!media.baseUrl?.startsWith("https://media.darkrune.app")) {
    mismatches.push(`media-manifest.json baseUrl is "${media.baseUrl}", expected https://media.darkrune.app`);
  }
}

if (mismatches.length > 0) {
  console.error("\n[check-app-parity] FAILED — App capabilities changed without updating the website!\n");
  for (const m of mismatches) {
    console.error(`  • ${m}`);
  }
  console.error(
    "\nAction: Reflect the app change in website/src/data/app-facts.json and the relevant pages (HomePage, DocsPage, AgentsPage, ComparePage, or upload-r2.mjs).\n"
  );
  process.exit(1);
}

console.log(
  `[check-app-parity] PASSED (v${actualVersion}, macOS ${facts.minMacOS}, ${facts.mcpTools.length} MCP tools, ${facts.mcpResources.length} MCP resources, ${facts.cliCommandCount} CLI cmds, ${lookCount} Looks, ${facts.cameraProfilesCount} profiles, ${actualIcons.length} icons, ${actualShots.length} R2 screenshots in sync).`
);
