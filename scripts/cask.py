#!/usr/bin/env python3
"""Render the Homebrew cask for sambitcreate/homebrew-tap (stdlib only).

  python3 scripts/cask.py --version 0.4.0 --sha256 <dmg sha256> > Casks/darkrune.rb
"""

from __future__ import annotations

import argparse
import re
import sys

_SHA_RE = re.compile(r"^[0-9a-f]{64}$")
_VERSION_RE = re.compile(r"^\d+\.\d+\.\d+$")

TEMPLATE = """\
cask "darkrune" do
  version "{version}"
  sha256 "{sha256}"

  url "https://github.com/sambitcreate/darkrune/releases/download/v#{{version}}/Darkrune-v#{{version}}-macos-arm64.dmg"
  name "Darkrune"
  desc "GPU-accelerated RAW photo editor"
  homepage "https://github.com/sambitcreate/darkrune"

  livecheck do
    url :url
    strategy :github_latest
  end

  auto_updates true
  depends_on arch: :arm64
  depends_on macos: :sonoma

  app "Darkrune.app"
  binary "#{{appdir}}/Darkrune.app/Contents/MacOS/dr"

  zap trash: [
    "~/.config/darkrune",
    "~/Library/Caches/com.sambitcreate.darkrune",
    "~/Library/HTTPStorages/com.sambitcreate.darkrune",
    "~/Library/Preferences/com.sambitcreate.darkrune.plist",
    "~/Library/Saved Application State/com.sambitcreate.darkrune.savedState",
  ]
end
"""


def render_cask(version: str, sha256: str) -> str:
    if not _VERSION_RE.match(version):
        raise ValueError(f"cask version must be a stable X.Y.Z, got {version!r}")
    if not _SHA_RE.match(sha256):
        raise ValueError(f"sha256 must be 64 lowercase hex chars, got {sha256!r}")
    return TEMPLATE.format(version=version, sha256=sha256)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--version", required=True)
    parser.add_argument("--sha256", required=True)
    args = parser.parse_args(argv)
    sys.stdout.write(render_cask(args.version, args.sha256))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
