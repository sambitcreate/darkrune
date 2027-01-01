#!/usr/bin/env bash
# Idempotent, non-interactive development environment setup for Darkrune.
# Invoked automatically by .agents/environment.json in remote/collaborator VMs.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# 1. Install required Linux build dependencies (matching .github/workflows/ci.yml).
if [ "$(uname -s)" = "Linux" ] && command -v apt-get >/dev/null 2>&1; then
  pkgs=(
    mold
    pkg-config
    libxkbcommon-dev
    libwayland-dev
    libdbus-1-dev
    libfontconfig1-dev
    libssl-dev
  )
  missing=()
  for p in "${pkgs[@]}"; do
    dpkg -s "$p" >/dev/null 2>&1 || missing+=("$p")
  done
  if [ "${#missing[@]}" -gt 0 ]; then
    sudo apt-get update
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${missing[@]}"
  fi
fi

# 2. Verify required toolchains are installed (fail fast rather than skipping silently).
command -v cargo >/dev/null 2>&1 || {
  echo "Error: cargo is required but not found in PATH." >&2
  exit 1
}
command -v pnpm >/dev/null 2>&1 || {
  echo "Error: pnpm is required but not found in PATH." >&2
  exit 1
}

# 3. Write a dedicated Linux env file and prepend a single source line to ~/.bashrc
#    without modifying or removing any existing interactive guard (case $- in ... esac).
if [ "$(uname -s)" = "Linux" ]; then
  env_dir="$HOME/.config/darkrune"
  env_file="$env_dir/env.sh"
  mkdir -p "$env_dir"
  cat > "$env_file" <<'EOF'
# Managed by Darkrune scripts/setup_env.sh
export DARKRUNE_ALLOW_NO_GPU=1
if command -v mold >/dev/null 2>&1; then
  case " ${RUSTFLAGS:-} " in
    *"-fuse-ld=mold"*) ;;
    *) export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C link-arg=-fuse-ld=mold" ;;
  esac
fi
EOF

  source_line='[ -f "$HOME/.config/darkrune/env.sh" ] && . "$HOME/.config/darkrune/env.sh"'
  bashrc="$HOME/.bashrc"
  if [ ! -f "$bashrc" ]; then
    printf '%s\n' "$source_line" > "$bashrc"
  elif ! grep -qxF "$source_line" "$bashrc"; then
    tmp_bashrc="$(mktemp)"
    {
      printf '%s\n' "$source_line"
      cat "$bashrc"
    } > "$tmp_bashrc"
    mv "$tmp_bashrc" "$bashrc"
  fi
fi

# 4. Install tracked git hooks.
./scripts/install_hooks.sh

# 5. Install website dependencies.
pnpm --dir website install --frozen-lockfile

# 6. Pre-fetch locked Rust crate dependencies.
cargo fetch --locked
