"""Tests cloudflare-baseline.py on a copy of the files it reads and writes, with a registry made here (no network)."""
import base64
import contextlib
import hashlib
import importlib.util
import io
import json
import os
import re
import shutil
import tarfile
import tempfile
import unittest
from datetime import timedelta
from pathlib import Path
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("baseline", Path(__file__).with_name("cloudflare-baseline.py"))
baseline = importlib.util.module_from_spec(spec)
spec.loader.exec_module(baseline)
pins = baseline.pins
RUN = "https://github.com/example/hermet/actions/runs/1"


def types_archive(text):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as tar:
        entry = tarfile.TarInfo("package/dist/index.d.mts")
        entry.size = len(text.encode())
        tar.addfile(entry, io.BytesIO(text.encode()))
    return out.getvalue()


class Registry:
    """The packages' metadata and archives, by URL."""

    def __init__(self):
        self.packages = {"wrangler": {"dist-tags": {}, "versions": {}, "time": {}}, baseline.CONFIG: {"dist-tags": {}, "versions": {}, "time": {}}}
        self.types, self.down = {}, False

    def publish(self, name, version, ago, latest=True, **entry):
        data = self.packages[name]
        data["versions"][version] = entry
        data["time"][version] = (baseline.now() - ago).isoformat().replace("+00:00", "Z")
        if latest:
            data["dist-tags"]["latest"] = version

    def get(self, url):
        if self.down:
            raise baseline.subprocess.CalledProcessError(22, ["curl", url])
        path = url.removeprefix(pins.REGISTRY + "/")
        name = path.replace("%2F", "/")
        if name in self.packages:
            return json.dumps(self.packages[name]).encode()
        if found := re.fullmatch(re.escape(baseline.CONFIG) + r"/([0-9.]+)", path):
            archive = types_archive(self.types[found[1]])
            return json.dumps({"dist": {"tarball": "archive:" + found[1], "integrity": "sha512-" + base64.b64encode(hashlib.sha512(archive).digest()).decode()}}).encode()
        if url.startswith("archive:"):
            return types_archive(self.types[url[8:]])
        raise AssertionError("not asked for in these tests: " + url)


class Baseline(unittest.TestCase):
    def setUp(self):
        root = Path.cwd()
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, root)
        os.chdir(tmp.name)
        files = {str(pins.SOURCE), "crates/hermet-cli/Cargo.toml"} | {file for file, _ in baseline.PLACES}
        files |= {f"crates/hermet-cli/tests/{suite}/expected.txt" for suite in baseline.SUITES}
        for file in files:
            Path(file).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(root / file, file)
        self.release = baseline.hermet_version()
        pinned, self.runtime, packages = pins.current(pins.SOURCE.read_text())
        major = max(pins.stable(pinned), pins.stable(baseline.comparison_version()))[0]
        self.wrangler, self.next_wrangler, self.next_runtime = f"{major + 1}.0.0", f"{major + 1}.1.0", "1.20990101.1"
        self.registry = Registry()
        self.registry.publish("wrangler", pinned, timedelta(days=9), dependencies={"workerd": self.runtime})
        self.registry.publish("wrangler", self.wrangler, timedelta(days=2), dependencies={"workerd": self.next_runtime}, engines={"node": ">=22"})
        self.registry.publish(baseline.CONFIG, "1.0.0", timedelta(days=9))
        self.registry.publish(baseline.CONFIG, "1.1.0", timedelta(days=2))
        self.registry.types = {"1.0.0": "type A = 1;\n", "1.1.0": "type A = 1;\ntype B = 2;\n"}
        for target, name, value in ((pins, "get", self.registry.get), (pins, "checksum", lambda p, v: [hashlib.sha256((p + v + part).encode()).hexdigest() for part in ("archive", "exe")])):
            mock = patch.object(target, name, side_effect=value)
            mock.start()
            self.addCleanup(mock.stop)

    def run_command(self, *arguments):
        """What the command printed; its message is raised as SystemExit."""
        out = io.StringIO()
        with contextlib.redirect_stdout(out), patch.object(baseline.subprocess, "run") as grep:
            grep.return_value.stdout = ""
            baseline.main(list(arguments))
        return out.getvalue()

    def refused(self, text, *arguments):
        with self.assertRaises(SystemExit) as stopped:
            self.run_command(*arguments)
        self.assertIn(text, str(stopped.exception))

    def compare(self, wrangler=None, runtime=None):
        lines = {"WRANGLER": wrangler or self.wrangler, "HERMET_WORKERD_BIN": pins.version_line(runtime or self.next_runtime)}
        with patch.dict(os.environ, {name: name for name in lines}), patch.object(
                baseline.subprocess, "check_output", side_effect=lambda command, text: lines[command[0]] + "\n"):
            return self.run_command("compared", "--run", RUN)

    def review(self, *changes):
        snapshot = baseline.load()
        snapshot["configuration_review"]["changes"] = list(changes)
        baseline.save(snapshot)

    def complete(self):
        self.run_command("capture", "--previous-config", "1.0.0")
        self.compare()
        self.review({"change": "B", "decision": "supported"})

    def edit(self, change):
        snapshot = baseline.load()
        change(snapshot)
        baseline.save(snapshot)

    def test_a_release_from_capture_to_check(self):
        self.refused("is missing", "check", self.release)
        self.refused("--previous-config", "capture")
        self.assertFalse(baseline.BASELINE.exists())
        printed = self.run_command("capture", "--previous-config", "1.0.0", "--config-diff", "config.diff")
        self.assertIn("asks for: >=22", printed)
        self.assertIn("+type B = 2;", Path("config.diff").read_text())
        # The pin and every place moved with it
        self.assertEqual(pins.current(pins.SOURCE.read_text())[:2], (self.wrangler, self.next_runtime))
        self.assertEqual(baseline.comparison_version(), self.wrangler)
        # Both parts that a person or another run adds are asked for, in one message
        with self.assertRaises(SystemExit) as stopped:
            self.run_command("check", self.release)
        self.assertIn("comparison with Wrangler", str(stopped.exception))
        self.assertIn("not reviewed", str(stopped.exception))
        self.compare()
        self.review({"change": "B", "decision": "supported"})
        self.assertIn("recorded, compared and reviewed", self.run_command("check", self.release))
        self.assertIn("were the latest stable releases", self.run_command("verify"))
        self.assertIn(RUN, self.run_command("summary"))

    def test_a_baseline_of_another_release_is_stale(self):
        self.complete()
        self.refused(f"is of Hermet {self.release}, not 99.0.0", "check", "99.0.0")

    def test_the_next_release_compares_with_the_configuration_of_the_last_one(self):
        self.complete()
        manifest = Path("crates/hermet-cli/Cargo.toml")
        manifest.write_text(manifest.read_text().replace(f'version = "{self.release}"', 'version = "99.0.0"', 1))
        self.run_command("capture")
        snapshot = baseline.load()
        self.assertEqual((snapshot["hermet"], snapshot["configuration_review"]), ("99.0.0", {"previous": "1.1.0", "types_differ": False, "changes": []}))
        self.assertIsNone(snapshot["comparison"], "results of the last release are not taken over")

    def test_the_configuration_a_release_is_compared_with_cannot_be_replaced(self):
        self.complete()
        manifest = Path("crates/hermet-cli/Cargo.toml")
        manifest.write_text(manifest.read_text().replace(f'version = "{self.release}"', 'version = "99.0.0"', 1))
        self.registry.publish(baseline.CONFIG, "1.2.0", timedelta(hours=1))
        self.registry.types["1.2.0"] = "type A = 1;\ntype B = 3;\n"
        # 1.2.0 with itself would show no change to review
        before = baseline.BASELINE.read_text()
        for other in ("1.2.0", "1.0.0"):
            self.refused("is compared with @cloudflare/config 1.1.0", "capture", "--previous-config", other)
            self.assertEqual(baseline.BASELINE.read_text(), before)
        self.run_command("capture", "--previous-config", "1.1.0")
        self.compare()
        self.assertEqual(baseline.load()["configuration_review"], {"previous": "1.1.0", "types_differ": True, "changes": None})
        self.refused("from 1.1.0 to 1.2.0 are not reviewed", "check", "99.0.0")
        # A refresh compares with the same version, also when the configuration has moved again
        self.registry.publish(baseline.CONFIG, "1.3.0", timedelta(minutes=30))
        self.registry.types["1.3.0"] = "type A = 1;\ntype B = 4;\n"
        self.refused("is compared with @cloudflare/config 1.1.0", "capture", "--refresh", "a fix", "--previous-config", "1.3.0")
        self.run_command("capture", "--refresh", "a fix")
        self.assertEqual(baseline.load()["configuration_review"], {"previous": "1.1.0", "types_differ": True, "changes": None})
        self.compare()
        self.refused("from 1.1.0 to 1.3.0 are not reviewed", "check", "99.0.0")

    def test_a_workerd_that_the_wrangler_does_not_ship(self):
        self.complete()
        self.edit(lambda s: s["workerd"].update(version=self.runtime))
        self.refused(f"ships workerd {self.next_runtime}, and the snapshot has {self.runtime}", "verify")
        self.refused("pins workerd", "check", self.release)
        self.registry.packages["wrangler"]["versions"][self.wrangler]["dependencies"]["workerd"] = "^" + self.next_runtime
        self.refused("does not name one exact stable workerd", "verify")

    def test_unchanged_answers_are_still_recorded_with_their_version(self):
        self.run_command("capture", "--previous-config", "1.0.0")
        self.review({"change": "B", "decision": "supported"})
        # expected.txt is as it was, and that alone is not a comparison
        self.refused("comparison with Wrangler", "check", self.release)
        with self.assertRaisesRegex(SystemExit, "WRANGLER is version 1.2.3"):
            self.compare(wrangler="1.2.3")
        with self.assertRaisesRegex(SystemExit, "HERMET_WORKERD_BIN is"):
            self.compare(runtime=self.runtime)
        self.compare()
        self.assertEqual(baseline.load()["comparison"]["wrangler"], self.wrangler)
        self.run_command("check", self.release)
        # Answers that change after the comparison were not the ones it recorded
        with Path("crates/hermet-cli/tests/kv/expected.txt").open("a") as answers:
            answers.write("one more\n")
        self.refused("kv/expected.txt is not the file the comparison recorded", "check", self.release)

    def test_a_new_release_upstream_during_the_review_changes_nothing(self):
        self.complete()
        self.edit(lambda s: s.update(captured_at=(baseline.now() - timedelta(days=1)).isoformat()))
        self.registry.publish("wrangler", self.next_wrangler, timedelta(hours=1), dependencies={"workerd": "1.20990102.1"})
        self.registry.publish(baseline.CONFIG, "1.2.0", timedelta(hours=1))
        before = baseline.BASELINE.read_text()
        self.run_command("verify")
        self.run_command("check", self.release)
        self.refused("they are kept", "capture")
        self.assertEqual(baseline.BASELINE.read_text(), before)

    def test_an_explicit_refresh(self):
        self.refused("no snapshot", "capture", "--refresh", "a security fix")
        self.complete()
        # Nothing new upstream: what was compared and reviewed still holds
        self.run_command("capture", "--refresh", "try again")
        self.run_command("check", self.release)
        self.registry.publish("wrangler", self.next_wrangler, timedelta(hours=1), dependencies={"workerd": "1.20990102.1"})
        self.run_command("capture", "--refresh", "a security fix in workerd")
        snapshot = baseline.load()
        self.assertEqual((snapshot["wrangler"]["version"], snapshot["workerd"]["version"]), (self.next_wrangler, "1.20990102.1"))
        self.assertEqual([entry["reason"] for entry in snapshot["refreshed"]], ["try again", "a security fix in workerd"])
        self.assertEqual(snapshot["refreshed"][1]["replaced"]["wrangler"], self.wrangler)
        # The answers have to be recorded again; the configuration did not change, and its review stays
        self.refused("comparison with Wrangler", "check", self.release)
        self.assertEqual(len(snapshot["configuration_review"]["changes"]), 1)

    def test_a_version_that_was_not_the_latest(self):
        self.complete()
        self.edit(lambda s: s["config"].update(version="1.0.0"))
        self.refused("1.0.0 was not the latest stable release", "verify")
        self.edit(lambda s: s["config"].update(version="1.1.0"))
        # A deprecated release and a beta are not candidates; a time in the future is refused
        self.registry.publish(baseline.CONFIG, "1.5.0", timedelta(days=1), latest=False, deprecated="broken")
        self.registry.publish(baseline.CONFIG, "2.0.0-beta.1", timedelta(days=1), latest=False)
        self.run_command("verify")
        self.edit(lambda s: s.update(captured_at="2999-01-01T00:00:00Z"))
        self.refused("in the future", "verify")

    def test_a_registry_that_does_not_answer_writes_nothing(self):
        before = pins.SOURCE.read_text()
        self.registry.down = True
        self.refused("Could not read wrangler", "capture", "--previous-config", "1.0.0")
        self.assertFalse(baseline.BASELINE.exists())
        self.assertEqual(pins.SOURCE.read_text(), before)

    def test_places_and_pins_that_disagree(self):
        self.complete()
        for file, text in baseline.PLACES:
            source = Path(file).read_text()
            Path(file).write_text(source.replace(baseline.filled(text, self.wrangler), baseline.filled(text, "1.2.3")))
            self.refused(f"{file} does not say", "check", self.release)
            Path(file).write_text(source)
        pins.apply(dict(wrangler=self.next_wrangler, workerd=self.next_runtime, hashes=pins.current(pins.SOURCE.read_text())[2]))
        self.refused("If the pin moved after the snapshot", "check", self.release)

    def test_decisions_on_the_configuration(self):
        self.complete()
        for entry, message in (
            ({"decision": "supported"}, '"change" is missing'),
            ({"change": "B", "decision": "later"}, "supported, omitted or deferred"),
            ({"change": "B", "decision": "omitted"}, 'needs a "reason"'),
            ({"change": "B", "decision": "deferred", "issue": "#12"}, 'needs the "issue"'),
        ):
            self.review(entry)
            self.refused(message, "check", self.release)
        self.review()
        self.refused("is empty", "check", self.release)
        self.review({"change": "B", "decision": "omitted", "reason": "Hermet has no such binding."},
                    {"change": "C", "decision": "deferred", "issue": "https://github.com/example/hermet/issues/12"})
        self.run_command("check", self.release)

    def test_a_file_that_capture_did_not_write(self):
        self.complete()
        self.edit(lambda s: s.pop("wrangler"))
        self.refused("does not have the form", "check", self.release)
        baseline.BASELINE.write_text("{")
        self.refused("is not JSON", "check", self.release)


if __name__ == "__main__":
    unittest.main()
