"""Exercise the updater against the real pin locations without using the network."""
import base64
import hashlib
import importlib.util
import io
import json
import tarfile
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("pins", Path(__file__).with_name("update-workerd.py"))
pins = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pins)


class Update(unittest.TestCase):
    def setUp(self):
        root = Path.cwd()
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, root)
        os.chdir(tmp.name)
        pins.SOURCE.parent.mkdir(parents=True)
        for path in (pins.SOURCE, Path("README.md")):
            shutil.copy(root / path, path)
        self.source = pins.SOURCE.read_text()
        self.old, self.runtime, self.packages = pins.current(self.source)
        self.next = f"{pins.stable(self.old)[0] + 1}.0.0"

    def test_no_update(self):
        with patch.object(pins, "get", return_value=json.dumps({"version": self.old})) as get:
            self.assertIsNone(pins.discover(self.source))
            get.assert_called_once()

    def test_bad_metadata(self):
        for value in ("4.0.0-beta.1", "^1.20261216.1", "1.2.3\nextra"):
            with self.assertRaises(ValueError):
                pins.stable(value)

    def test_integrity(self):
        url = pins.REGISTRY + "/@cloudflare/workerd-linux-64/-/workerd-linux-64-" + self.runtime + ".tgz"
        sri = "sha512-" + base64.b64encode(hashlib.sha512(b"archive").digest()).decode()
        data = json.dumps({"dist": {"tarball": url, "integrity": sri}})
        with patch.object(pins, "get", side_effect=[data, b"changed"]):
            with self.assertRaisesRegex(ValueError, "integrity"):
                pins.checksum("linux-64", self.runtime)

    def test_hashes_the_archive_and_the_executable(self):
        for platform, suffix in (("windows-64", ".exe"), ("linux-64", "")):
            output = io.BytesIO()
            with tarfile.open(fileobj=output, mode="w:gz") as package:
                member = tarfile.TarInfo("package/bin/workerd" + suffix)
                member.size = 3
                package.addfile(member, io.BytesIO(b"exe"))
            archive = output.getvalue()
            url = f"{pins.REGISTRY}/@cloudflare/workerd-{platform}/-/workerd-{platform}-{self.runtime}.tgz"
            sri = "sha512-" + base64.b64encode(hashlib.sha512(archive).digest()).decode()
            data = json.dumps({"dist": {"tarball": url, "integrity": sri}})
            with patch.object(pins, "get", side_effect=[data, archive]):
                self.assertEqual(pins.checksum(platform, self.runtime),
                                 [hashlib.sha256(x).hexdigest() for x in (archive, b"exe")])

    def test_update_and_reject_missing_platform(self):
        new = "1.20990101.1"
        data = json.dumps({"version": self.next, "dependencies": {"workerd": new}})
        hashes = {p: [hashlib.sha256((p + part).encode()).hexdigest() for part in ("archive", "exe")] for p in self.packages}
        with patch.object(pins, "get", return_value=data), patch.object(
                pins, "checksum", side_effect=lambda p, v: hashes[p]):
            candidate = pins.discover(self.source)
        with self.assertRaises(ValueError):
            pins.apply(dict(candidate, hashes={}))
        with self.assertRaises(ValueError):
            pins.apply(dict(candidate, hashes={p: pair[:1] for p, pair in hashes.items()}))
        self.assertEqual(self.source, pins.SOURCE.read_text())
        pins.apply(candidate)
        result = pins.SOURCE.read_text()
        self.assertEqual(pins.current(result), (self.next, new, hashes))
        self.assertIn("workerd 2099-01-01", result)
        self.assertIn(f"workerd-linux-64-{new}.tgz", result)
        self.assertIn(f"({new}, the one Wrangler {self.next} ships)", Path("README.md").read_text())

    def test_new_wrangler_same_runtime(self):
        readme = Path("README.md")
        expected = readme.read_text().replace(
            f"the one Wrangler {self.old} ships", f"the one Wrangler {self.next} ships")
        pins.apply(dict(wrangler=self.next, workerd=self.runtime, hashes=self.packages))
        self.assertEqual(readme.read_text(), expected)
        self.assertEqual(pins.current(pins.SOURCE.read_text()), (self.next, self.runtime, self.packages))


if __name__ == "__main__":
    unittest.main()
