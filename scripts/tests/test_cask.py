import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from cask import render_cask  # noqa: E402

SHA = "a" * 64


class CaskTests(unittest.TestCase):
    def test_render_contains_version_and_sha(self):
        out = render_cask("0.4.0", SHA)
        self.assertEqual(out.count('version "0.4.0"'), 1)
        self.assertEqual(out.count(f'sha256 "{SHA}"'), 1)
        self.assertIn('auto_updates true', out)
        self.assertIn('depends_on macos: :sonoma', out)
        self.assertIn('binary "#{appdir}/Darkrune.app/Contents/MacOS/dr"', out)

    def test_render_rejects_bad_sha(self):
        for bad in ["", "A" * 64, "a" * 63, "g" * 64]:
            with self.assertRaises(ValueError):
                render_cask("0.4.0", bad)

    def test_render_rejects_prerelease_version(self):
        with self.assertRaises(ValueError):
            render_cask("0.5.0-rc.1", SHA)

    def test_render_is_deterministic(self):
        a = render_cask("0.4.0", SHA)
        self.assertEqual(a, render_cask("0.4.0", SHA))
        self.assertTrue(a.endswith("end\n"))


if __name__ == "__main__":
    unittest.main()
