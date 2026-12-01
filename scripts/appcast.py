#!/usr/bin/env python3
"""Maintain Darkrune's Sparkle 2 appcast (stdlib only).

  python3 scripts/appcast.py is-stable v0.4.0          # exit 0 stable, 1 prerelease
  python3 scripts/appcast.py add --feed IN --out OUT --version 0.4.0 --url URL \
      --sign-update-output 'sparkle:edSignature="…" length="…"' \
      --notes-file NOTES.md --notes-url URL [--pub-date RFC2822] [--max-items 10]
"""

from __future__ import annotations

import argparse
import re
import sys
import xml.etree.ElementTree as ET
from email.utils import formatdate

SPARKLE_NS = "http://www.andymatuschak.org/xml-namespaces/sparkle"
MIN_SYSTEM_VERSION = "14.0"
HARDWARE_REQUIREMENTS = "arm64"

ET.register_namespace("sparkle", SPARKLE_NS)

_SIGN_RE = re.compile(r'sparkle:edSignature="([^"]+)"\s+length="(\d+)"')


def _s(tag: str) -> str:
    return f"{{{SPARKLE_NS}}}{tag}"


def is_stable_tag(tag: str) -> bool:
    """Stable tags look like v1.2.3; anything with a pre-release suffix (`-`) is not."""
    return "-" not in tag


def parse_sign_update(output: str) -> tuple[str, int]:
    """Parse `sign_update` output: sparkle:edSignature="…" length="…"."""
    match = _SIGN_RE.search(output)
    if not match:
        raise ValueError(f"unrecognised sign_update output: {output!r}")
    return match.group(1), int(match.group(2))


def _build_item(
    *, version: str, url: str, signature: str, length: int,
    notes_markdown: str, notes_url: str, pub_date: str,
) -> ET.Element:
    item = ET.Element("item")
    ET.SubElement(item, "title").text = f"Darkrune {version}"
    ET.SubElement(item, "pubDate").text = pub_date
    ET.SubElement(item, _s("version")).text = version
    ET.SubElement(item, _s("shortVersionString")).text = version
    ET.SubElement(item, _s("minimumSystemVersion")).text = MIN_SYSTEM_VERSION
    ET.SubElement(item, _s("hardwareRequirements")).text = HARDWARE_REQUIREMENTS
    ET.SubElement(item, _s("fullReleaseNotesLink")).text = notes_url
    desc = ET.SubElement(item, "description", {_s("format"): "markdown"})
    desc.text = notes_markdown
    ET.SubElement(
        item,
        "enclosure",
        {
            "url": url,
            _s("edSignature"): signature,
            "length": str(length),
            "type": "application/octet-stream",
        },
    )
    return item


def add_item(
    feed_xml: str, *, version: str, url: str, signature: str, length: int,
    notes_markdown: str, notes_url: str, pub_date: str, max_items: int = 10,
) -> str:
    """Insert (or replace) `version` as the newest item and keep at most `max_items`."""
    root = ET.fromstring(feed_xml)
    channel = root.find("channel")
    if channel is None:
        raise ValueError("feed has no <channel>")

    for existing in channel.findall("item"):
        v = existing.find(_s("version"))
        if v is not None and v.text == version:
            channel.remove(existing)

    new_item = _build_item(
        version=version, url=url, signature=signature, length=length,
        notes_markdown=notes_markdown, notes_url=notes_url, pub_date=pub_date,
    )
    children = list(channel)
    first_item = next((i for i, c in enumerate(children) if c.tag == "item"), len(children))
    channel.insert(first_item, new_item)

    for stale in channel.findall("item")[max_items:]:
        channel.remove(stale)

    ET.indent(root, space="  ")
    body = ET.tostring(root, encoding="unicode")
    return '<?xml version="1.0" encoding="utf-8"?>\n' + body + "\n"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)

    stable = sub.add_parser("is-stable")
    stable.add_argument("tag")

    add = sub.add_parser("add")
    add.add_argument("--feed", required=True)
    add.add_argument("--out", required=True)
    add.add_argument("--version", required=True)
    add.add_argument("--url", required=True)
    add.add_argument("--sign-update-output", required=True)
    add.add_argument("--notes-file", required=True)
    add.add_argument("--notes-url", required=True)
    add.add_argument("--pub-date", default=None)
    add.add_argument("--max-items", type=int, default=10)

    args = parser.parse_args(argv)
    if args.cmd == "is-stable":
        return 0 if is_stable_tag(args.tag) else 1

    signature, length = parse_sign_update(args.sign_update_output)
    with open(args.feed, encoding="utf-8") as fh:
        feed = fh.read()
    with open(args.notes_file, encoding="utf-8") as fh:
        notes = fh.read().strip()
    out = add_item(
        feed, version=args.version, url=args.url, signature=signature, length=length,
        notes_markdown=notes, notes_url=args.notes_url,
        pub_date=args.pub_date or formatdate(usegmt=True), max_items=args.max_items,
    )
    with open(args.out, "w", encoding="utf-8") as fh:
        fh.write(out)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
