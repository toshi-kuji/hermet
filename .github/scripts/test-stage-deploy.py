"""Exercise the same staging command as the deploy jobs, without a token or network."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().with_name("stage-deploy.py")


class StageDeploy(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.site = Path(tmp.name) / "site"
        self.site.mkdir()
        (self.site / "cloudflare.rs").write_text("checkout")
        self.download = Path(tmp.name) / "download"
        self.add("build/index.js")
        self.add("build/snippets/a/inline0.js")
        self.add(".hermet/build-record.json")

    def add(self, name):
        path = self.download / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(name)
        return path

    def stage(self, *args, ok=True):
        result = subprocess.run([sys.executable, "-I", SCRIPT, self.download, *args],
                                cwd=self.site, capture_output=True, text=True)
        self.assertEqual((self.site / "cloudflare.rs").read_text(), "checkout")
        if ok:
            self.assertEqual(result.returncode, 0, result.stderr)
            for path in self.download.rglob("*"):
                if path.is_file():
                    self.assertEqual((self.site / path.relative_to(self.download)).read_bytes(), path.read_bytes())
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse((self.site / "build").exists())

    def test_public_files(self):
        self.add(".hermet/public/_headers")
        self.add(".hermet/public/guide/index.html")
        self.stage()

    def test_worker_only(self):
        self.stage()
        self.assertFalse((self.site / ".hermet/public").exists())

    def test_law_fonts_only_when_requested(self):
        self.add("static/fonts/serif.woff2")
        self.stage(ok=False)
        extra = self.add("static/fonts/notes.txt")
        self.stage("--fonts", ok=False)
        extra.unlink()
        self.stage("--fonts")

    def test_unrelated_files(self):
        for name in ("cloudflare.rs", ".hermet/config-runner/state", "src/lib.rs"):
            with self.subTest(name=name):
                extra = self.add(name)
                self.stage(ok=False)
                extra.unlink()
                if extra.parent != self.download:
                    extra.parent.rmdir()

    def test_links_and_special_files(self):
        path = self.download / "build/extra"
        path.symlink_to(self.site)
        self.stage(ok=False)
        path.unlink()
        path.hardlink_to(self.download / "build/index.js")
        self.stage(ok=False)
        path.unlink()
        os.mkfifo(path)
        self.stage(ok=False)

    def test_missing_inputs(self):
        for name in ("build/index.js", ".hermet/build-record.json"):
            (self.download / name).unlink()
            self.stage(ok=False)
            self.add(name)

    def test_existing_state(self):
        (self.site / ".hermet").mkdir()
        self.stage(ok=False)


if __name__ == "__main__":
    unittest.main()
