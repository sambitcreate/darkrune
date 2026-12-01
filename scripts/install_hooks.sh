#!/usr/bin/env bash
# Configures Git to use Darkrune's tracked hooks in .githooks/.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

chmod +x "$ROOT/.githooks/pre-commit" "$ROOT/scripts/update_readme_screenshots.sh"
git config core.hooksPath .githooks

echo "Installed Darkrune git hooks (core.hooksPath = .githooks)."
echo "  - pre-commit: checks stray PNGs and verifies docs/assets/darkroom-*.png stay in sync with UI changes."
