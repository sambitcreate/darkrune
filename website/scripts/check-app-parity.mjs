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

const packageMacos = fs.readFileSync(path.join(repoRoot, "scripts/package_macos.sh"), "utf8");
const minSys = packageMacos.match(/<key>LSMinimumSystemVersion<\/key>\s*<string>([^<]+)<\/string>/);
const plistMajor = minSys ? minSys[1].split(".")[0] : null;
const expectedMinMacOS = plistMajor ? `${plistMajor}+` : null;
if (!facts.minMacOS) {
  mismatches.push(`website/src/data/app-facts.json is missing minMacOS`);
} else if (expectedMinMacOS && facts.minMacOS !== expectedMinMacOS) {
  mismatches.push(
    `scripts/package_macos.sh LSMinimumSystemVersion is "${minSys[1]}" (expected minMacOS "${expectedMinMacOS}"), but app-facts.json has "${facts.minMacOS}"`
  );
}

// 2. MCP tools (crates/mcp/src/**/*.rs)
const mcpFiles = walkRs(path.join(repoRoot, "crates/mcp/src"));
const actualTools = [];
for (const file of mcpFiles) {
  const src = fs.readFileSync(file, "utf8");
  for (const m of src.matchAll(/name:\s*"(darkrune_[a-z0-9_]+)"/g)) {
    actualTools.push(m[1]);
  }
}
diffSets("MCP tools (crates/mcp/src)", actualTools, facts.mcpTools);

// 3. MCP resources (crates/mcp/src/tools.rs)
const toolsRs = fs.readFileSync(path.join(repoRoot, "crates/mcp/src/tools.rs"), "utf8");
const actualResources = [];
for (const m of toolsRs.matchAll(/"uri":\s*"(darkrune:\/\/[^"]+)"/g)) {
  actualResources.push(m[1]);
}
diffSets("MCP resources (crates/mcp/src/tools.rs)", actualResources, facts.mcpResources);

// 4. dr CLI subcommand count (pub enum Command in crates/cli/src/main.rs)
const cliMain = fs.readFileSync(path.join(repoRoot, "crates/cli/src/main.rs"), "utf8");
const enumStart = cliMain.indexOf("pub enum Command {");
if (enumStart !== -1) {
  let depth = 0;
  let end = enumStart;
  for (let i = cliMain.indexOf("{", enumStart); i < cliMain.length; i += 1) {
    if (cliMain[i] === "{") depth += 1;
    else if (cliMain[i] === "}") {
      depth -= 1;
      if (depth === 0) {
        end = i;
        break;
      }
    }
  }
  const enumBody = cliMain.slice(cliMain.indexOf("{", enumStart) + 1, end);
  // Top-level enum variants are indented by 4 spaces and start with an uppercase identifier
  const variants = [];
  let braceLevel = 0;
  for (const line of enumBody.split("\n")) {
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

if (mismatches.length > 0) {
  console.error("\n[check-app-parity] FAILED — App capabilities changed without updating the website!\n");
  for (const m of mismatches) {
    console.error(`  • ${m}`);
  }
  console.error(
    "\nAction: Reflect the app change in website/src/data/app-facts.json and the relevant pages (HomePage, DocsPage, AgentsPage, ComparePage, or sync-assets.mjs).\n"
  );
  process.exit(1);
}

console.log(
  `[check-app-parity] PASSED (v${actualVersion}, ${actualTools.length} MCP tools, ${actualResources.length} MCP resources, ${facts.cliCommandCount} CLI cmds, ${lookCount} Looks, ${facts.cameraProfilesCount} profiles, ${actualIcons.length} icons, ${actualShots.length} screenshots in sync).`
);
