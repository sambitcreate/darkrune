import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const WEBSITE_ROOT = path.resolve(__dirname, "../..");
export const DIST_DIR = path.join(WEBSITE_ROOT, "dist");

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".webmanifest": "application/manifest+json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".webp": "image/webp",
  ".ico": "image/x-icon",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
  ".xml": "application/xml; charset=utf-8",
  ".txt": "text/plain; charset=utf-8",
};

const CLEAN_ROUTE_FILES = new Map([
  ["/", "index.html"],
  ["/docs", "docs.html"],
  ["/compare", "compare.html"],
  ["/agents", "agents.html"],
  ["/changelog", "changelog.html"],
]);

/**
 * Parse Cloudflare Pages/Workers `_headers` syntax into ordered `{ pattern, headers }` rules.
 */
export function parseHeadersFile(filePath) {
  if (!fs.existsSync(filePath)) return [];
  const raw = fs.readFileSync(filePath, "utf8");
  const rules = [];
  let current = null;

  for (const rawLine of raw.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;

    if (!/^\s/.test(rawLine)) {
      current = { pattern: trimmed, headers: [] };
      rules.push(current);
    } else if (current) {
      const idx = trimmed.indexOf(":");
      if (idx > 0) {
        const name = trimmed.slice(0, idx).trim();
        const value = trimmed.slice(idx + 1).trim();
        current.headers.push([name, value]);
      }
    }
  }
  return rules;
}

function matchesHeaderPattern(pattern, pathname) {
  if (pattern === "/*") return true;
  if (pattern.endsWith("/*")) {
    const prefix = pattern.slice(0, -1); // keep trailing slash
    return pathname.startsWith(prefix);
  }
  return pattern === pathname;
}

function collectHeadersForPath(rules, pathname) {
  const out = {};
  for (const rule of rules) {
    if (!matchesHeaderPattern(rule.pattern, pathname)) continue;
    for (const [name, value] of rule.headers) {
      out[name] = value;
    }
  }
  return out;
}

function normalizePathname(rawPath) {
  let pathname = rawPath || "/";
  try {
    pathname = decodeURIComponent(pathname);
  } catch {
    // keep raw
  }
  if (pathname.length > 1 && pathname.endsWith("/")) {
    pathname = pathname.slice(0, -1);
  }
  return pathname;
}

/**
 * Start an in-process static HTTP server serving `website/dist/` with real `_headers` CSP.
 */
export async function startDistServer(distDir = DIST_DIR) {
  if (!fs.existsSync(path.join(distDir, "index.html"))) {
    throw new Error(`Missing built site at ${distDir} — run "pnpm run build" first.`);
  }

  const resolvedDist = path.resolve(distDir);
  const headerRules = parseHeadersFile(path.join(resolvedDist, "_headers"));

  const server = http.createServer((req, res) => {
    const method = req.method || "GET";
    if (method !== "GET" && method !== "HEAD") {
      res.writeHead(405, { "Content-Type": "text/plain; charset=utf-8" });
      res.end("Method Not Allowed");
      return;
    }

    const url = new URL(req.url || "/", "http://127.0.0.1");
    const pathname = normalizePathname(url.pathname);
    const headers = collectHeadersForPath(headerRules, pathname);

    // Mirror _redirects convenience redirect
    if (pathname === "/releases") {
      res.writeHead(301, { ...headers, Location: "/changelog" });
      res.end();
      return;
    }

    let statusCode = 200;
    let filePath = null;

    if (CLEAN_ROUTE_FILES.has(pathname)) {
      filePath = path.join(resolvedDist, CLEAN_ROUTE_FILES.get(pathname));
    } else {
      const candidate = path.resolve(resolvedDist, `.${pathname}`);
      if (
        candidate.startsWith(resolvedDist + path.sep) &&
        fs.existsSync(candidate) &&
        fs.statSync(candidate).isFile()
      ) {
        filePath = candidate;
      } else {
        statusCode = 404;
        filePath = path.join(resolvedDist, "404.html");
      }
    }

    const ext = path.extname(filePath).toLowerCase();
    const contentType = headers["Content-Type"] || MIME_TYPES[ext] || "application/octet-stream";
    const body = fs.readFileSync(filePath);

    res.writeHead(statusCode, {
      ...headers,
      "Content-Type": contentType,
      "Content-Length": body.length,
    });
    if (method === "HEAD") {
      res.end();
    } else {
      res.end(body);
    }
  });

  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });

  const addr = server.address();
  const port = typeof addr === "object" && addr ? addr.port : 0;
  const baseUrl = `http://127.0.0.1:${port}`;

  return {
    server,
    port,
    baseUrl,
    headerRules,
    async close() {
      await new Promise((resolve) => server.close(resolve));
    },
  };
}
