import os
import sys
import unittest
import xml.etree.ElementTree as ET

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from appcast import add_item, is_stable_tag, parse_sign_update  # noqa: E402

SPARKLE = "http://www.andymatuschak.org/xml-namespaces/sparkle"
EMPTY = open(
    os.path.join(os.path.dirname(__file__), "..", "..", "packaging", "sparkle", "appcast.empty.xml"),
    encoding="utf-8",
).read()


def add(feed, version, sig="sig==", **kw):
    return add_item(
        feed,
        version=version,
        url=f"https://github.com/sambitcreate/darkrune/releases/download/v{version}/Darkrune-v{version}-macos-arm64.zip",
        signature=sig,
        length=1234,
        notes_markdown=kw.get("notes", "Notes"),
        notes_url=f"https://github.com/sambitcreate/darkrune/releases/tag/v{version}",
        pub_date="Tue, 01 Dec 2026 12:00:00 +0000",
        **({"max_items": kw["max_items"]} if "max_items" in kw else {}),
    )


def items(feed):
    return ET.fromstring(feed).find("channel").findall("item")


def version_of(item):
    return item.find(f"{{{SPARKLE}}}version").text


class AppcastTests(unittest.TestCase):
    def test_is_stable_tag(self):
        self.assertTrue(is_stable_tag("v0.4.0"))
        self.assertFalse(is_stable_tag("v0.5.0-rc.1"))

    def test_parse_sign_update(self):
        self.assertEqual(
            parse_sign_update('sparkle:edSignature="abc==" length="1623481"\n'),
            ("abc==", 1623481),
        )
        with self.assertRaises(ValueError):
            parse_sign_update("garbage")

    def test_add_item_to_empty_feed(self):
        out = items(add(EMPTY, "0.4.0"))
        self.assertEqual(len(out), 1)
        item = out[0]
        self.assertEqual(version_of(item), "0.4.0")
        self.assertEqual(item.find(f"{{{SPARKLE}}}shortVersionString").text, "0.4.0")
        self.assertEqual(item.find(f"{{{SPARKLE}}}minimumSystemVersion").text, "14.0")
        self.assertEqual(item.find(f"{{{SPARKLE}}}hardwareRequirements").text, "arm64")
        enc = item.find("enclosure")
        self.assertEqual(
            enc.get("url"),
            "https://github.com/sambitcreate/darkrune/releases/download/v0.4.0/Darkrune-v0.4.0-macos-arm64.zip",
        )
        self.assertEqual(enc.get(f"{{{SPARKLE}}}edSignature"), "sig==")
        self.assertEqual(enc.get("length"), "1234")
        self.assertEqual(enc.get("type"), "application/octet-stream")
        self.assertEqual(item.find("description").get(f"{{{SPARKLE}}}format"), "markdown")

    def test_add_item_newest_first(self):
        feed = add(add(EMPTY, "0.4.0"), "0.4.1")
        self.assertEqual([version_of(i) for i in items(feed)], ["0.4.1", "0.4.0"])

    def test_add_item_replaces_same_version(self):
        feed = add(add(EMPTY, "0.4.0", sig="first=="), "0.4.0", sig="second==")
        out = items(feed)
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0].find("enclosure").get(f"{{{SPARKLE}}}edSignature"), "second==")

    def test_add_item_caps_history(self):
        feed = EMPTY
        for n in range(12):
            feed = add(feed, f"0.{n + 1}.0", max_items=10)
        versions = [version_of(i) for i in items(feed)]
        self.assertEqual(len(versions), 10)
        self.assertEqual(versions[0], "0.12.0")
        self.assertNotIn("0.1.0", versions)
        self.assertNotIn("0.2.0", versions)

    def test_output_parses_and_keeps_namespace(self):
        feed = add(EMPTY, "0.4.0")
        ET.fromstring(feed)
        self.assertIn(f'xmlns:sparkle="{SPARKLE}"', feed)

    def test_notes_cdata_survives_special_chars(self):
        feed = add(EMPTY, "0.4.0", notes="a < b & **c**")
        self.assertEqual(items(feed)[0].find("description").text, "a < b & **c**")


if __name__ == "__main__":
    unittest.main()
