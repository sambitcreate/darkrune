import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import appFacts from "../data/app-facts.json";
import { REPO_URL } from "../data/releases";
import "../styles/mobile-data.css";

type ClientId = "claude-desktop" | "claude-code" | "cursor" | "antigravity" | "windsurf" | "any-mcp" | "cli";

interface ClientGuide {
  id: ClientId;
  label: string;
  mode: string;
  steps: string[];
  code: string;
}

const CLIENT_GUIDES: ClientGuide[] = [
  {
    id: "claude-desktop",
    label: "Claude Desktop",
    mode: "Live Canvas or Background",
    steps: [
      "Open Darkrune on your Mac and enable the local MCP server in Settings (or keep Darkrune closed for background edits).",
      "Open Claude Desktop → Settings → Developer → Edit Config (claude_desktop_config.json).",
      "Paste the configuration below and restart Claude Desktop.",
    ],
    code: `{
  "mcpServers": {
    "darkrune": {
      "command": "/Applications/Darkrune.app/Contents/MacOS/dr",
      "args": ["mcp"]
    }
  }
}`,
  },
  {
    id: "claude-code",
    label: "Claude Code",
    mode: "Live Canvas (HTTP) or Stdio",
    steps: [
      "Ensure Darkrune is installed in /Applications (or dr is on your PATH).",
      "Run either command below to connect Claude Code to Darkrune's live canvas or headless stdio server.",
    ],
    code: `# Option A — Live Canvas (watch edits appear in Darkrune with ⌘Z undo)
claude mcp add --transport http darkrune http://127.0.0.1:37420/mcp

# Option B — Background / Headless (works even when the app window is closed)
claude mcp add darkrune -- /Applications/Darkrune.app/Contents/MacOS/dr mcp`,
  },
  {
    id: "cursor",
    label: "Cursor",
    mode: "Live Canvas (Streamable HTTP)",
    steps: [
      "Open Cursor Settings → Tools & MCP → New MCP Server (or edit ~/.cursor/mcp.json).",
      "Add Darkrune's local endpoint below. Open any photo in Darkrune and ask Cursor to grade or apply a look.",
    ],
    code: `{
  "mcpServers": {
    "darkrune": {
      "url": "http://127.0.0.1:37420/mcp"
    }
  }
}`,
  },
  {
    id: "antigravity",
    label: "Antigravity",
    mode: "Live Canvas + Bundled SKILL.md",
    steps: [
      "Add Darkrune's Streamable HTTP server to your Antigravity MCP config.",
      "Optionally include Darkrune's bundled skills/darkrune/SKILL.md so the agent knows every look, layer, and export shortcut.",
    ],
    code: `{
  "mcpServers": {
    "darkrune": {
      "url": "http://127.0.0.1:37420/mcp"
    }
  }
}`,
  },
  {
    id: "windsurf",
    label: "Windsurf",
    mode: "Live Canvas or Stdio",
    steps: [
      "Open Windsurf → Settings → Cascade → MCP Servers (mcp_config.json).",
      "Paste the local Darkrune MCP entry below and refresh tools.",
    ],
    code: `{
  "mcpServers": {
    "darkrune": {
      "serverUrl": "http://127.0.0.1:37420/mcp"
    }
  }
}`,
  },
  {
    id: "any-mcp",
    label: "Any MCP Client",
    mode: "Standard MCP 2025-11-25",
    steps: [
      "Darkrune implements the standard MCP 2025-11-25 spec over both Streamable HTTP and stdio.",
      "Use Streamable HTTP (http://127.0.0.1:37420/mcp) while the app is open for live ⌘Z edits, or launch `dr mcp` over stdio for background workflows.",
    ],
    code: `# Streamable HTTP endpoint (binds strictly to 127.0.0.1)
http://127.0.0.1:37420/mcp

# Or start an HTTP server from the terminal:
/Applications/Darkrune.app/Contents/MacOS/dr mcp --http --port 37420

# Or run stdio transport directly:
/Applications/Darkrune.app/Contents/MacOS/dr mcp`,
  },
  {
    id: "cli",
    label: "Terminal (dr CLI)",
    mode: "36 Commands · Scripts & Batch Jobs",
    steps: [
      "Darkrune bundles the dr binary inside Darkrune.app/Contents/MacOS/dr.",
      "Use it in shell scripts, Makefiles, or agent workflows to inspect, grade, apply Looks, and export folders.",
    ],
    code: `# Inspect, grade, apply an Analog Look, and export 16-bit PSD + WebP
dr inspect DSC04120.ARW --include histogram
dr edit DSC04120.ARW --set exposure=+0.45 --set temperature=5600
dr look apply DSC04120.ARW "Portra 400 Cotton Print" --macro halation=0.35
dr export DSC04120.ARW --format psd16 --color-space display-p3 --out ./print/
dr export DSC04120.ARW --format webp --out ./web/`,
  },
];

const EXAMPLES = [
  {
    prompt: "\"Warm up this portrait folder and match skin tones to my hero shot.\"",
    detail: "Reads your reference frame, balances exposure & white balance across the folder, and updates sidecars non-destructively.",
  },
  {
    prompt: "\"Give these 12 product photos a tactile cotton-paper film look with subtle halation.\"",
    detail: "Applies an Analog Look, tunes halation and texture macros, and renders fast previews so you can review every frame.",
  },
  {
    prompt: "\"Flag any blurry shots or closed eyes, then export the picks as 16-bit PSDs and WebPs.\"",
    detail: "Runs on-device AI sharpness & eye-blink review, marks picks, and exports multiple deliverables in parallel.",
  },
];

const TOOL_GROUPS = [
  {
    name: "Inspect & Preview",
    tools: [
      "darkrune_get_schema",
      "darkrune_inspect_photo",
      "darkrune_analyze_photo",
      "darkrune_preview_photo",
      "darkrune_diff_photo",
    ],
    desc: "Inspect EXIF, recipes, histograms, render fast agent previews, and verify color changes.",
  },
  {
    name: "Color, Layers & AI Masks",
    tools: [
      "darkrune_edit_photo",
      "darkrune_edit_layers",
      "darkrune_smart_adjust",
      "darkrune_models",
    ],
    desc: "Adjust every tone/color slider, build 16 AI mask layers, match exposure across shoots, and undo with ⌘Z.",
  },
  {
    name: "Analog Looks & Textures",
    tools: [
      "darkrune_creative_kb",
      "darkrune_creative_stack",
      "darkrune_looks",
    ],
    desc: "Explore 20 film stocks & 12 paper substrates, build custom texture stacks, and apply repeatable Looks.",
  },
  {
    name: "Culling, Metadata & Export",
    tools: [
      "darkrune_cull_or_export",
      "darkrune_cull_assist",
      "darkrune_manage_workflow",
      "darkrune_metadata",
      "darkrune_batch_rename",
      "darkrune_albums",
      "darkrune_interop",
    ],
    desc: "AI focus/blink culling, IPTC keywords, Smart Albums, batch rename, and 7-format print/web export.",
  },
];

export function AgentsPage() {
  const [clientId, setClientId] = useState<ClientId>("claude-desktop");
  const [copied, setCopied] = useState(false);
  const tabButtonRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const copyTimeoutRef = useRef<number | null>(null);

  const current = CLIENT_GUIDES.find((g) => g.id === clientId) ?? CLIENT_GUIDES[0];

  useEffect(() => {
    return () => {
      if (copyTimeoutRef.current !== null) {
        window.clearTimeout(copyTimeoutRef.current);
      }
    };
  }, []);

  function selectClient(nextId: ClientId) {
    setClientId(nextId);
    setCopied(false);
    if (copyTimeoutRef.current !== null) {
      window.clearTimeout(copyTimeoutRef.current);
      copyTimeoutRef.current = null;
    }
  }

  function handleTabKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    let nextIndex: number | null = null;
    if (event.key === "ArrowRight") {
      nextIndex = (index + 1) % CLIENT_GUIDES.length;
    } else if (event.key === "ArrowLeft") {
      nextIndex = (index - 1 + CLIENT_GUIDES.length) % CLIENT_GUIDES.length;
    } else if (event.key === "Home") {
      nextIndex = 0;
    } else if (event.key === "End") {
      nextIndex = CLIENT_GUIDES.length - 1;
    }
    if (nextIndex === null) return;
    event.preventDefault();
    selectClient(CLIENT_GUIDES[nextIndex].id);
    tabButtonRefs.current[nextIndex]?.focus();
  }

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(current.code);
      setCopied(true);
      if (copyTimeoutRef.current !== null) {
        window.clearTimeout(copyTimeoutRef.current);
      }
      copyTimeoutRef.current = window.setTimeout(() => {
        setCopied(false);
        copyTimeoutRef.current = null;
      }, 1600);
    } catch {
      // Clipboard unavailable
    }
  }

  return (
    <div className="wrap agents-page">
      <section className="page-header">
        <div className="page-kicker">MCP &amp; CLI</div>
        <h1>Connect Darkrune to any AI agent</h1>
        <p>
          Every color wheel, film look, mask layer, and export option in Darkrune is available via{" "}
          <strong>MCP (Model Context Protocol)</strong> and the <code>dr</code> CLI, so you can
          pair Darkrune with Claude, Cursor, Antigravity, Windsurf, or your own scripts.
        </p>
      </section>

      {/* WHAT YOU CAN ASK AN AGENT */}
      <h2 className="sr-only">What you can ask an agent</h2>
      <div className="grid-3">
        {EXAMPLES.map((ex) => (
          <article key={ex.prompt} className="card">
            <div>
              <h3>{ex.prompt}</h3>
              <p>{ex.detail}</p>
            </div>
          </article>
        ))}
      </div>

      {/* INTERACTIVE CLIENT SETUP PICKER */}
      <section className="section-block">
        <h2 className="section-heading">Setup in 30 seconds</h2>

        <div className="filter-row" role="tablist" aria-label="Choose your AI agent or client">
          {CLIENT_GUIDES.map((guide, index) => {
            const isSelected = clientId === guide.id;
            return (
              <button
                key={guide.id}
                ref={(el) => {
                  tabButtonRefs.current[index] = el;
                }}
                id={`agent-tab-${guide.id}`}
                type="button"
                role="tab"
                tabIndex={isSelected ? 0 : -1}
                aria-selected={isSelected}
                aria-controls={`agent-panel-${guide.id}`}
                className={`pill pill-sm pill-ghost${isSelected ? " is-active" : ""}`}
                onClick={() => selectClient(guide.id)}
                onKeyDown={(event) => handleTabKeyDown(event, index)}
              >
                {guide.label}
              </button>
            );
          })}
        </div>

        <div
          className="code-card"
          role="tabpanel"
          id={`agent-panel-${current.id}`}
          aria-labelledby={`agent-tab-${current.id}`}
          tabIndex={0}
        >
          <div className="code-card-head">
            <div className="code-card-title">
              <strong>{current.label}</strong>
              <span className="guide-mode">{current.mode}</span>
            </div>
            <button type="button" className="pill pill-sm pill-secondary" onClick={handleCopy}>
              {copied ? "Copied" : "Copy"}
            </button>
          </div>
          <span className="sr-only" role="status" aria-live="polite">
            {copied ? `Copied ${current.label} configuration to clipboard.` : ""}
          </span>

          <div className="guide-steps">
            <ol>
              {current.steps.map((step) => (
                <li key={step}>{step}</li>
              ))}
            </ol>
          </div>

          <pre>
            <code>{current.code}</code>
          </pre>
        </div>

        <p className="footnote">
          <strong>Private &amp; safe by design:</strong> Darkrune&apos;s MCP server only listens on
          your own Mac (<code>127.0.0.1</code>), never overwrites original files, defaults exports
          to <code>overwrite: false</code>, and makes every live edit undoable with <code>⌘Z</code>.
        </p>
      </section>

      {/* TOOL OVERVIEW */}
      <section className="section-block">
        <h2 className="section-heading">
          {appFacts.mcpTools.length} MCP tools · {appFacts.mcpResources.length} resources ·{" "}
          {appFacts.cliCommandCount} CLI commands
        </h2>
        <div className="tool-grid">
          {TOOL_GROUPS.map((g) => (
            <article key={g.name} className="tool-card">
              <h3>{g.name}</h3>
              <p>{g.desc}</p>
              <ul className="tool-chip-list" aria-label={`${g.name} MCP tools`}>
                {g.tools.map((tool) => (
                  <li key={tool}>
                    <code>{tool}</code>
                  </li>
                ))}
              </ul>
            </article>
          ))}
        </div>

        <div className="strip-more">
          <a
            href={`${REPO_URL}/blob/main/skills/darkrune/SKILL.md`}
            target="_blank"
            rel="noopener noreferrer"
            className="accent-link"
          >
            View the bundled Agent SKILL.md on GitHub ↗
          </a>
        </div>
      </section>

      <div className="section-block" />
    </div>
  );
}
