"""Test the fhl updater offline against the pin locations in this checkout."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("fhl", Path(__file__).with_name("update-fhl.py"))
fhl = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fhl)


class Update(unittest.TestCase):
    @patch.object(subprocess, "run")
    def test_only_stable_and_numeric_order(self, run):
        run.return_value.stdout = "\n".join(
            json.dumps(dict(tag_name=tag, draft=draft, prerelease=pre))
            for tag, draft, pre in [
                ("v1.0.0", False, True), ("v2.0.0", True, False), ("v3.0.0-beta", False, False),
                ("v0.10.0", False, False), ("v0.9.9", False, False),
            ]
        )
        self.assertEqual(fhl.latest(), "v0.10.0")
        self.assertTrue(run.call_args.kwargs["check"])
        self.assertIn("--paginate", run.call_args.args[0])
        run.return_value.stdout = ""
        with self.assertRaises(ValueError):
            fhl.latest()
        run.side_effect = subprocess.CalledProcessError(1, "gh")
        with self.assertRaises(subprocess.CalledProcessError):
            fhl.latest()

    def test_archive_must_match_one_named_checksum(self):
        digest = hashlib.sha256(b"archive").hexdigest()
        row = f"{digest}  fhl_v0.9.0_linux_amd64.tar.gz\n".encode()
        with patch.object(fhl, "download", side_effect=[row, b"archive"]):
            self.assertEqual(fhl.verify("v0.9.0"), digest)
        for sums in [row, b"", row + row, row.replace(b"amd64", b"arm64")]:
            with patch.object(fhl, "download", side_effect=[sums, b"bad"]), self.assertRaises(ValueError):
                fhl.verify("v0.9.0")

    def test_edit_the_real_pin_and_readme_only_for_an_upgrade(self):
        root = Path.cwd()
        old = fhl.pin()
        new = f"v{fhl.number(old)[0] + 1}.0.0"
        with tempfile.TemporaryDirectory() as temp:
            os.chdir(temp)
            try:
                fhl.ACTION.parent.mkdir(parents=True)
                for path in (fhl.ACTION, fhl.README):
                    shutil.copyfile(root / path, path)
                for tag, digest in [(old, "a"*64), ("v0.0.0", "a"*64), (new + "-beta", "a"*64), (new, "bad")]:
                    with self.assertRaises(ValueError):
                        fhl.apply(tag, digest)
                fhl.apply(new, "a"*64)
                self.assertEqual(fhl.pin(), new)
                self.assertIn("FHL_SHA256: " + "a"*64, fhl.ACTION.read_text())
                self.assertIn(f"fhl_{new}_linux_amd64.tar.gz", fhl.ACTION.read_text())
                self.assertIn(f"fhl ({new})", fhl.README.read_text())
            finally:
                os.chdir(root)


if __name__ == "__main__":
    unittest.main()
