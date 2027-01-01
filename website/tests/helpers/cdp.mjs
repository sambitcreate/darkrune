import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const WEBSITE_ROOT = path.resolve(__dirname, "../..");

function loadMediaDimensions() {
  const manifestPath = path.join(WEBSITE_ROOT, "src/data/media-manifest.json");
  const dims = new Map();
  if (!fs.existsSync(manifestPath)) return dims;
  try {
    const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
    for (const group of [manifest.darkroom, manifest.icons]) {
      if (!group || typeof group !== "object") continue;
      for (const entry of Object.values(group)) {
        if (entry?.url && entry?.width && entry?.height) {
          dims.set(entry.url, { width: entry.width, height: entry.height });
        }
      }
    }
    if (manifest.og?.url && manifest.og?.width && manifest.og?.height) {
      dims.set(manifest.og.url, { width: manifest.og.width, height: manifest.og.height });
    }
  } catch {
    // ignore malformed manifest
  }
  return dims;
}

function findPlaywrightChromium() {
  const cacheDirs = [
    path.join(os.homedir(), "Library/Caches/ms-playwright"),
    path.join(os.homedir(), ".cache/ms-playwright"),
  ];

  for (const cacheDir of cacheDirs) {
    if (!fs.existsSync(cacheDir)) continue;
    const entries = fs.readdirSync(cacheDir).sort().reverse();
    for (const dir of entries) {
      if (!dir.startsWith("chromium")) continue;
      const base = path.join(cacheDir, dir);
      const candidates = [
        path.join(base, "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"),
        path.join(base, "chrome-mac/Chromium.app/Contents/MacOS/Chromium"),
        path.join(base, "chrome-linux/chrome"),
        path.join(base, "chrome-headless-shell-mac-arm64/chrome-headless-shell"),
        path.join(base, "chrome-headless-shell-linux64/chrome-headless-shell"),
      ];
      for (const c of candidates) {
        if (fs.existsSync(c)) return c;
      }
    }
  }
  return null;
}

export function findChromeBinary() {
  if (process.env.CHROME_PATH) {
    if (fs.existsSync(process.env.CHROME_PATH)) return process.env.CHROME_PATH;
    throw new Error(`CHROME_PATH does not exist: ${process.env.CHROME_PATH}`);
  }

  const standardCandidates = [
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
  ];

  for (const candidate of standardCandidates) {
    if (fs.existsSync(candidate)) return candidate;
  }

  const pw = findPlaywrightChromium();
  if (pw) return pw;

  throw new Error(
    "No Chrome/Chromium binary found. Install Google Chrome or set CHROME_PATH."
  );
}

const KEY_DEFS = {
  Tab: { key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 },
  Escape: { key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 },
  Enter: { key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 },
  Space: { key: " ", code: "Space", windowsVirtualKeyCode: 32 },
  ArrowLeft: { key: "ArrowLeft", code: "ArrowLeft", windowsVirtualKeyCode: 37 },
  ArrowUp: { key: "ArrowUp", code: "ArrowUp", windowsVirtualKeyCode: 38 },
  ArrowRight: { key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 },
  ArrowDown: { key: "ArrowDown", code: "ArrowDown", windowsVirtualKeyCode: 40 },
  Home: { key: "Home", code: "Home", windowsVirtualKeyCode: 36 },
  End: { key: "End", code: "End", windowsVirtualKeyCode: 35 },
};

/**
 * Launch headless Chrome and return a lightweight zero-dependency CDP controller.
 */
export async function launchCdpBrowser() {
  const chromePath = findChromeBinary();
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), "darkrune-web-cdp-"));
  const mediaDims = loadMediaDimensions();

  const proc = spawn(
    chromePath,
    [
      "--headless=new",
      "--disable-gpu",
      "--no-sandbox",
      "--disable-dev-shm-usage",
      "--disable-background-networking",
      "--disable-default-apps",
      "--disable-extensions",
      "--mute-audio",
      "--remote-debugging-port=0",
      `--user-data-dir=${userDataDir}`,
      "about:blank",
    ],
    { stdio: ["ignore", "pipe", "pipe"] }
  );

  const wsBrowserUrl = await new Promise((resolve, reject) => {
    let stderr = "";
    const timer = setTimeout(() => {
      reject(new Error(`Timed out waiting for Chrome DevTools port.\n${stderr}`));
    }, 15000);

    proc.stderr.on("data", (chunk) => {
      stderr += chunk.toString();
      const match = stderr.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (match) {
        clearTimeout(timer);
        resolve(match[1]);
      }
    });

    proc.once("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`Chrome exited prematurely (${code}).\n${stderr}`));
    });
  });

  const debugHttpBase = wsBrowserUrl
    .replace(/^ws:/, "http:")
    .replace(/\/devtools\/browser\/.*$/, "");
  const targets = await (await fetch(`${debugHttpBase}/json/list`)).json();
  const pageTarget = targets.find((t) => t.type === "page");
  if (!pageTarget?.webSocketDebuggerUrl) {
    proc.kill("SIGKILL");
    throw new Error("Could not locate Chrome page debugging target.");
  }

  const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.addEventListener("open", resolve, { once: true });
    ws.addEventListener("error", reject, { once: true });
  });

  let nextId = 1;
  const pending = new Map();
  const eventListeners = new Map();

  ws.addEventListener("message", (event) => {
    const msg = JSON.parse(typeof event.data === "string" ? event.data : event.data.toString());
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject } = pending.get(msg.id);
      pending.delete(msg.id);
      if (msg.error) reject(new Error(`${msg.error.message} (CDP ${msg.id})`));
      else resolve(msg.result);
    } else if (msg.method) {
      const list = eventListeners.get(msg.method);
      if (list) {
        for (const fn of [...list]) fn(msg.params);
      }
    }
  });

  function send(method, params = {}) {
    return new Promise((resolve, reject) => {
      const id = nextId++;
      pending.set(id, { resolve, reject });
      ws.send(JSON.stringify({ id, method, params }));
    });
  }

  function on(method, fn) {
    if (!eventListeners.has(method)) eventListeners.set(method, new Set());
    eventListeners.get(method).add(fn);
    return () => eventListeners.get(method)?.delete(fn);
  }

  function once(method, timeoutMs = 15000) {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        off();
        reject(new Error(`Timed out waiting for CDP event ${method}`));
      }, timeoutMs);
      const off = on(method, (params) => {
        clearTimeout(timer);
        off();
        resolve(params);
      });
    });
  }

  const diagnostics = {
    consoleErrors: [],
    consoleWarnings: [],
    exceptions: [],
    cspViolations: [],
  };

  on("Runtime.consoleAPICalled", (params) => {
    const text = (params.args || [])
      .map((a) => (a.value !== undefined ? String(a.value) : a.description || a.type))
      .join(" ");
    if (params.type === "error") {
      if (text.startsWith("__DARKRUNE_CSP_VIOLATION__")) {
        diagnostics.cspViolations.push(text.replace("__DARKRUNE_CSP_VIOLATION__", "").trim());
      } else {
        diagnostics.consoleErrors.push(text);
      }
    } else if (params.type === "warning") {
      diagnostics.consoleWarnings.push(text);
    }
  });

  on("Runtime.exceptionThrown", (params) => {
    const detail = params.exceptionDetails;
    const msg = detail?.exception?.description || detail?.text || "Uncaught exception";
    diagnostics.exceptions.push(msg);
  });

  // Intercept third-party analytics & R2 media so tests are 100% deterministic & offline-safe
  on("Fetch.requestPaused", async (params) => {
    const url = params.request.url;
    try {
      if (
        url.startsWith("https://umami.bitcreate.cloud/") ||
        url.startsWith("https://static.cloudflareinsights.com/") ||
        url.startsWith("https://cloudflareinsights.com/")
      ) {
        await send("Fetch.fulfillRequest", {
          requestId: params.requestId,
          responseCode: 200,
          responseHeaders: [
            { name: "Content-Type", value: "application/javascript; charset=utf-8" },
            { name: "Access-Control-Allow-Origin", value: "*" },
          ],
          body: "",
        });
        return;
      }

      if (url.startsWith("https://media.darkrune.app/")) {
        const { width, height } = mediaDims.get(url) ?? { width: 1200, height: 800 };
        const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}"><rect width="100%" height="100%" fill="#181715"/></svg>`;
        await send("Fetch.fulfillRequest", {
          requestId: params.requestId,
          responseCode: 200,
          responseHeaders: [
            { name: "Content-Type", value: "image/svg+xml" },
            { name: "Cache-Control", value: "public, max-age=3600" },
          ],
          body: Buffer.from(svg, "utf8").toString("base64"),
        });
        return;
      }

      await send("Fetch.continueRequest", { requestId: params.requestId });
    } catch {
      // Request may have been cancelled during navigation
    }
  });

  await send("Page.enable");
  await send("Runtime.enable");
  await send("Fetch.enable", {
    patterns: [
      { urlPattern: "https://umami.bitcreate.cloud/*" },
      { urlPattern: "https://static.cloudflareinsights.com/*" },
      { urlPattern: "https://cloudflareinsights.com/*" },
      { urlPattern: "https://media.darkrune.app/*" },
    ],
  });

  // Record every CSP violation immediately on every document load
  await send("Page.addScriptToEvaluateOnNewDocument", {
    source: `
      window.__darkruneCspViolations = [];
      document.addEventListener("securitypolicyviolation", (event) => {
        const summary = [
          event.violatedDirective || event.effectiveDirective,
          event.blockedURI || "(inline)",
          event.sourceFile ? event.sourceFile + ":" + event.lineNumber : "",
        ].filter(Boolean).join(" | ");
        window.__darkruneCspViolations.push(summary);
        console.error("__DARKRUNE_CSP_VIOLATION__ " + summary);
      });
    `,
  });

  async function evalJs(fn, ...args) {
    const serializedArgs = args.map((a) => JSON.stringify(a)).join(", ");
    const expression = `(${fn.toString()})(${serializedArgs})`;
    const res = await send("Runtime.evaluate", {
      expression,
      returnByValue: true,
      awaitPromise: true,
    });
    if (res.exceptionDetails) {
      const msg =
        res.exceptionDetails.exception?.description ||
        res.exceptionDetails.text ||
        "Runtime.evaluate exception";
      throw new Error(msg);
    }
    return res.result?.value;
  }

  async function setViewport(width, height, opts = {}) {
    const mobile = opts.mobile ?? width <= 820;
    const deviceScaleFactor = opts.deviceScaleFactor ?? (mobile ? 2 : 1);
    await send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor,
      mobile,
    });
    // Allow ResizeObserver / matchMedia listeners to flush two animation frames
    await evalJs(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve))
        )
    );
  }

  async function goto(url) {
    const loaded = once("Page.loadEventFired");
    await send("Page.navigate", { url });
    await loaded;
    await evalJs(
      () =>
        new Promise((resolve) => {
          const done = () =>
            requestAnimationFrame(() => requestAnimationFrame(resolve));
          if (document.fonts && document.fonts.ready) {
            document.fonts.ready.then(done, done);
          } else {
            done();
          }
        })
    );
  }

  async function clickPoint(x, y) {
    await send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      x,
      y,
      button: "none",
    });
    await send("Input.dispatchMouseEvent", {
      type: "mousePressed",
      x,
      y,
      button: "left",
      clickCount: 1,
    });
    await send("Input.dispatchMouseEvent", {
      type: "mouseReleased",
      x,
      y,
      button: "left",
      clickCount: 1,
    });
    await evalJs(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve))
        )
    );
  }

  async function wheel(x, y, deltaY) {
    await send("Input.dispatchMouseEvent", {
      type: "mouseWheel",
      x,
      y,
      deltaX: 0,
      deltaY,
    });
    await evalJs(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve))
        )
    );
  }

  async function pressKey(name, { shiftKey = false } = {}) {
    const def = KEY_DEFS[name] ?? { key: name, code: name, windowsVirtualKeyCode: 0 };
    const modifiers = shiftKey ? 8 : 0;
    await send("Input.dispatchKeyEvent", {
      type: "rawKeyDown",
      key: def.key,
      code: def.code,
      windowsVirtualKeyCode: def.windowsVirtualKeyCode,
      nativeVirtualKeyCode: def.windowsVirtualKeyCode,
      modifiers,
    });
    await send("Input.dispatchKeyEvent", {
      type: "keyUp",
      key: def.key,
      code: def.code,
      windowsVirtualKeyCode: def.windowsVirtualKeyCode,
      nativeVirtualKeyCode: def.windowsVirtualKeyCode,
      modifiers,
    });
    await evalJs(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve))
        )
    );
  }

  async function waitFor(predicateFn, args = [], { timeoutMs = 3000, intervalMs = 25, label = "condition" } = {}) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const value = await evalJs(predicateFn, ...args);
      if (value) return value;
      await new Promise((r) => setTimeout(r, intervalMs));
    }
    throw new Error(`Timed out after ${timeoutMs}ms waiting for ${label}`);
  }

  function resetDiagnostics() {
    diagnostics.consoleErrors.length = 0;
    diagnostics.consoleWarnings.length = 0;
    diagnostics.exceptions.length = 0;
    diagnostics.cspViolations.length = 0;
  }

  async function close() {
    try {
      ws.close();
    } catch {
      // ignore
    }
    if (proc.exitCode === null) {
      proc.kill("SIGTERM");
      await Promise.race([
        new Promise((resolve) => proc.once("exit", resolve)),
        new Promise((resolve) =>
          setTimeout(() => {
            try {
              proc.kill("SIGKILL");
            } catch {
              // ignore
            }
            resolve();
          }, 2000)
        ),
      ]);
    }
    try {
      fs.rmSync(userDataDir, { recursive: true, force: true });
    } catch {
      // ignore
    }
  }

  return {
    send,
    on,
    evalJs,
    setViewport,
    goto,
    clickPoint,
    wheel,
    pressKey,
    waitFor,
    diagnostics,
    resetDiagnostics,
    close,
  };
}
