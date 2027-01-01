#!/usr/bin/env bash
# Zero-compile pre-push guardrails for Darkrune (adapted from anomalyco/opencode-rune).
# Runs in <1s with zero Cargo invocations.
#
# Rules enforced:
#   1. Single `anomalyco/rune` rev pin across every Cargo.toml in the workspace.
#   2. macOS cursor discipline: ratchet `Cursor::Pointer` count across `crates/app/src/`
#      down toward 0 (standard macOS controls use `Cursor::Default`; reserve hand pointer for links).
#   3. No `target/debug` drift: warns if `target/debug` exists (--release-only hygiene per AGENTS.md).
#   4. File-size ratchet: flags any `.rs` file in `crates/app/src/` > 800 lines and enforces
#      per-file baseline ceilings so monoliths never silently grow larger.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

exec python3 - "$ROOT" "$@" <<'PY'
import glob
import os
import re
import subprocess
import sys

root = sys.argv[1]
errors = 0
warnings = 0

print("== Darkrune Guardrails ==")

# ── 1. Single `anomalyco/rune` rev pin across all Cargo.toml files ────────────
try:
    import tomllib  # Python 3.11+
except ImportError:
    tomllib = None  # type: ignore[assignment]


def collect_rune_git_deps_from_toml(text: str, rel: str) -> list[tuple[str, str | None]]:
    found: list[tuple[str, str | None]] = []
    if tomllib is not None:
        doc = tomllib.loads(text)

        def walk(node, path: str) -> None:
            if isinstance(node, dict):
                git_url = node.get("git")
                if isinstance(git_url, str) and "github.com/anomalyco/rune" in git_url:
                    rev = node.get("rev")
                    loc = f"{rel}:{path}" if path else rel
                    found.append((loc, rev if isinstance(rev, str) and rev else None))
                for key, val in node.items():
                    child = f"{path}.{key}" if path else key
                    walk(val, child)
            elif isinstance(node, list):
                for idx, item in enumerate(node):
                    walk(item, f"{path}[{idx}]")

        walk(doc, "")
        return found

    # Fallback for Python <3.11: handle both inline tables and multi-line [table] sections.
    section: str | None = None
    sec_git_line: int | None = None
    sec_rev: str | None = None

    def flush_section() -> None:
        nonlocal sec_git_line, sec_rev
        if sec_git_line is not None:
            loc = f"{rel}:{sec_git_line}" + (f" [{section}]" if section else "")
            found.append((loc, sec_rev))
        sec_git_line = None
        sec_rev = None

    for lineno, raw in enumerate(text.splitlines(), 1):
        clean = raw.split("#", 1)[0].strip()
        if not clean:
            continue
        sec_m = re.match(r"^\[([^\]]+)\]$", clean)
        if sec_m:
            flush_section()
            section = sec_m.group(1).strip()
            continue
        if "github.com/anomalyco/rune" in clean:
            if "{" in clean:
                rev_m = re.search(r'\brev\s*=\s*"([^"]+)"', clean)
                found.append((f"{rel}:{lineno}", rev_m.group(1) if rev_m else None))
            else:
                sec_git_line = lineno
                rev_m = re.search(r'\brev\s*=\s*"([^"]+)"', clean)
                if rev_m:
                    sec_rev = rev_m.group(1)
        elif sec_git_line is not None and sec_rev is None:
            rev_m = re.match(r'^rev\s*=\s*"([^"]+)"', clean)
            if rev_m:
                sec_rev = rev_m.group(1)
    flush_section()
    return found


# Self-check: verify both inline tables and multi-line [workspace.dependencies.rune] tables work.
_toml_check = collect_rune_git_deps_from_toml(
    """
[dependencies]
rune-kit = { git = "https://github.com/anomalyco/rune", rev = "abc123" }

[workspace.dependencies.rune]
git = "https://github.com/anomalyco/rune"
rev = "abc123"

[dependencies.rune-missing]
git = "https://github.com/anomalyco/rune"
""",
    "<self-test>",
)
assert dict(_toml_check) == {
    "<self-test>:dependencies.rune-kit": "abc123",
    "<self-test>:workspace.dependencies.rune": "abc123",
    "<self-test>:dependencies.rune-missing": None,
}, f"TOML check failed: {_toml_check}"

manifests = sorted(
    [os.path.join(root, "Cargo.toml")]
    + glob.glob(os.path.join(root, "crates", "*", "Cargo.toml"))
)
revs: dict[str, list[str]] = {}
missing_rev: list[str] = []
total_rune_refs = 0

for manifest in manifests:
    if not os.path.isfile(manifest):
        continue
    rel = os.path.relpath(manifest, root)
    with open(manifest, "r", encoding="utf-8") as f:
        text = f.read()
    for loc, rev in collect_rune_git_deps_from_toml(text, rel):
        total_rune_refs += 1
        if not rev:
            missing_rev.append(loc)
        else:
            revs.setdefault(rev, []).append(loc)

if missing_rev:
    errors += 1
    print(f"  ERROR  [rune-rev] anomalyco/rune dep missing explicit rev pin: {', '.join(missing_rev)}")
elif len(revs) > 1:
    errors += 1
    summary = "; ".join(f"{r[:12]} ({', '.join(locs)})" for r, locs in sorted(revs.items()))
    print(f"  ERROR  [rune-rev] mismatched anomalyco/rune revs across workspace: {summary}")
elif len(revs) == 1:
    pinned_rev = next(iter(revs))
    print(f"  OK     [rune-rev] single pin {pinned_rev[:12]} across {total_rune_refs} entries")
else:
    warnings += 1
    print("  WARN   [rune-rev] no anomalyco/rune git dependencies found")

# ── 2. Cursor discipline check (`Cursor::Pointer` ratchet) ────────────────────
# macOS HIG / opencode-rune hygiene: standard controls, toolbar buttons, filter dots,
# and photo cards use `Cursor::Default`. Ratcheted to 0 across crates/app/src/.
CURSOR_POINTER_CEILING = 0

app_src = os.path.join(root, "crates", "app", "src")
rs_files = sorted(glob.glob(os.path.join(app_src, "**", "*.rs"), recursive=True))

# Single-pass left-to-right Rust lexer matching line comments, nested block comments,
# raw strings (r#*"..."#*), regular strings, and char literals without masking real code.
RUST_LEX_RE = re.compile(
    r"""
    (?P<line_comment>//[^\n]*)
    | (?P<block_open>/\*)
    | (?P<raw_open>(?<![A-Za-z0-9_])(?:b|c)?r(?P<hashes>\#*)")
    | (?P<string>"(?:\\.|[^"\\])*")
    | (?P<char>'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^'\\\n])')
    """,
    re.VERBOSE | re.DOTALL,
)


def strip_rust_comments_and_strings(src: str) -> str:
    out: list[str] = []
    pos = 0
    n = len(src)
    while pos < n:
        m = RUST_LEX_RE.search(src, pos)
        if not m:
            out.append(src[pos:])
            break
        out.append(src[pos : m.start()])
        kind = m.lastgroup
        if kind == "line_comment":
            out.append(" ")
            pos = m.end()
        elif kind == "block_open":
            depth = 1
            i = m.end()
            while i < n and depth > 0:
                if src.startswith("/*", i):
                    depth += 1
                    i += 2
                elif src.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
            out.append(" ")
            pos = i
        elif kind == "raw_open":
            closing = '"' + m.group("hashes")
            end_idx = src.find(closing, m.end())
            out.append('""')
            pos = n if end_idx == -1 else end_idx + len(closing)
        elif kind == "string":
            out.append('""')
            pos = m.end()
        elif kind == "char":
            out.append("''")
            pos = m.end()
    return "".join(out)


# Self-check: string/comment delimiters must never swallow subsequent real Rust code.
assert "Cursor::Pointer" in strip_rust_comments_and_strings('let s = "/*"; el.cursor(Cursor::Pointer);')
assert "Cursor::Pointer" in strip_rust_comments_and_strings("// /*\nel.cursor(Cursor::Pointer);")
assert "Cursor::Pointer" in strip_rust_comments_and_strings('let c = \'"\'; el.cursor(Cursor::Pointer);')
assert "Cursor::Pointer" in strip_rust_comments_and_strings("fn f<'a>(s: &'a str) { el.cursor(Cursor::Pointer); }")
assert "Cursor::Pointer" not in strip_rust_comments_and_strings('let s = r#"Cursor::Pointer"#;')
assert "Cursor::Pointer" not in strip_rust_comments_and_strings("/* outer /* inner */ Cursor::Pointer */")

cursor_hits: list[tuple[int, str]] = []
cursor_total = 0
for path in rs_files:
    rel = os.path.relpath(path, root)
    with open(path, "r", encoding="utf-8") as f:
        cleaned = strip_rust_comments_and_strings(f.read())
    n = len(re.findall(r"\bCursor::Pointer\b", cleaned))
    if n > 0:
        cursor_hits.append((n, rel))
        cursor_total += n

cursor_hits.sort(key=lambda item: (-item[0], item[1]))
if cursor_total > CURSOR_POINTER_CEILING:
    errors += 1
    print(
        f"  ERROR  [cursor] {cursor_total} Cursor::Pointer calls in crates/app/src/ "
        f"(ceiling {CURSOR_POINTER_CEILING}; ratchet down toward 0 for macOS HIG)"
    )
elif CURSOR_POINTER_CEILING == 0:
    print("  OK     [cursor] 0/0 Cursor::Pointer calls — macOS native arrow discipline verified")
else:
    print(
        f"  OK     [cursor] {cursor_total}/{CURSOR_POINTER_CEILING} Cursor::Pointer calls "
        f"across {len(cursor_hits)} file(s) (ratchet down toward 0)"
    )
for n, rel in cursor_hits[:8]:
    print(f"           {n:>3}  {rel}")
if len(cursor_hits) > 8:
    print(f"           ... and {len(cursor_hits) - 8} more file(s)")

# ── 3. No `target/debug` drift check ──────────────────────────────────────────
debug_dir = os.path.join(root, "target", "debug")
if os.path.isdir(debug_dir):
    warnings += 1
    size_str = "unknown size"
    try:
        out = subprocess.check_output(["du", "-sh", debug_dir], text=True).strip()
        size_str = out.split()[0]
    except Exception:
        pass
    print(
        f"  WARN   [storage] target/debug exists ({size_str}) — prefer --release-only builds "
        f"per AGENTS.md (`rm -rf target/debug`)"
    )
else:
    print("  OK     [storage] no target/debug drift (--release-only clean)")

# ── 4. File-size ratchet (`crates/app/src/*.rs`, soft limit 800 lines) ────────
SOFT_LIMIT = 800
# Baseline ceilings for legacy monoliths (>800 lines). Ceilings only go DOWN as files
# are decomposed into focused modules; any *new* file exceeding 800 lines fails immediately.
FILE_SIZE_CEILINGS: dict[str, int] = {
    "crates/app/src/state.rs": 10500,
    "crates/app/src/widgets.rs": 6400,
    "crates/app/src/creative_stack_ui.rs": 3600,
    "crates/app/src/main.rs": 3500,
    "crates/app/src/studio_panel.rs": 2150,
    "crates/app/src/layers_panel.rs": 1850,
    "crates/app/src/ui/lighting.rs": 1400,
    "crates/app/src/command_palette.rs": 1320,
    "crates/app/src/workspace_tests.rs": 1250,
    "crates/app/src/compositor.rs": 1250,
    "crates/app/src/metadata_view.rs": 1100,
    "crates/app/src/export_output_view.rs": 1000,
    "crates/app/src/ui/slider.rs": 900,
    "crates/app/src/workspace_state.rs": 900,
    "crates/app/src/ui/theme.rs": 900,
    "crates/app/src/ui/appearance.rs": 850,
    "crates/app/src/wave1a_tests.rs": 850,
}

oversized: list[tuple[int, str, int, bool]] = []
for path in rs_files:
    rel = os.path.relpath(path, root)
    with open(path, "r", encoding="utf-8") as f:
        lines = sum(1 for _ in f)
    if lines > SOFT_LIMIT:
        ceiling = FILE_SIZE_CEILINGS.get(rel, SOFT_LIMIT)
        failed = lines > ceiling
        oversized.append((lines, rel, ceiling, failed))

oversized.sort(key=lambda item: (-item[0], item[1]))
size_errors = sum(1 for item in oversized if item[3])
if size_errors > 0:
    errors += size_errors
    print(f"  ERROR  [file-size] {size_errors} file(s) exceeded ceiling (soft limit {SOFT_LIMIT}):")
else:
    print(f"  OK     [file-size] {len(oversized)} legacy file(s) >{SOFT_LIMIT} lines, 0 over ceiling:")

for lines, rel, ceiling, failed in oversized:
    tag = "ERROR" if failed else "warn "
    print(f"           {lines:>5}  {tag}  {rel} (ceiling {ceiling})")

# ── 5. Text-clip check (`.single_line()` + `.truncate_fade()` with tight lh < 20) ──
# Single-line inputs using `.truncate_fade()` MUST use a >=20pt line-height token
# (`ty::input_text`, `ty::input_mono`, `ty::command_input`) so descenders never clip.
TIGHT_TY_RE = re.compile(
    r"\bty::(?:brand_title|section_header|dialog_body|control_label_medium|control_label|button_compact|button_compact_rest|group_label|caption|badge_label|rail_label|mono_probe|mono_micro|mono_compact|mono_value|mono_status|mono_hud|code_block|code_inline)\b"
)
text_clip_hits: list[tuple[int, str]] = []
text_clip_total = 0
for path in rs_files:
    rel = os.path.relpath(path, root)
    with open(path, "r", encoding="utf-8") as f:
        src_lines = f.read().splitlines()
    file_hits = 0
    for idx, line in enumerate(src_lines):
        if ".truncate_fade(" in line:
            window = "\n".join(src_lines[max(0, idx - 6) : idx + 2])
            if ".single_line(" in window and TIGHT_TY_RE.search(window):
                file_hits += 1
    if file_hits > 0:
        text_clip_hits.append((file_hits, rel))
        text_clip_total += file_hits

text_clip_hits.sort(key=lambda item: (-item[0], item[1]))
if text_clip_total > 0:
    errors += 1
    print(
        f"  ERROR  [text-clip] {text_clip_total} `.single_line().truncate_fade()` call(s) "
        f"with tight line-height (<20pt) across {len(text_clip_hits)} file(s) "
        f"(use ty::input_text / ty::input_mono / ty::command_input)"
    )
    for n, rel in text_clip_hits[:6]:
        print(f"           {n:>3}  {rel}")
    if len(text_clip_hits) > 6:
        print(f"           ... and {len(text_clip_hits) - 6} more file(s)")
else:
    print("  OK     [text-clip] 0 tight-lh `.single_line().truncate_fade()` calls")

# ── Summary ───────────────────────────────────────────────────────────────────
if errors > 0:
    print(f"guardrails: FAILED ({errors} error(s), {warnings} warning(s))")
    sys.exit(1)

print(f"guardrails: OK (0 errors, {warnings} warning(s))")
PY
