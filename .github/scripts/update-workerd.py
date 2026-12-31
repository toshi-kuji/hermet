"""Resolve Wrangler's runtime and prepare a reproducible update without running npm code."""
import base64
import hashlib
import io
import json
import tarfile
import os
import re
import subprocess
import sys
from datetime import datetime
from pathlib import Path

SOURCE = Path("crates/hermet-cli/src/workerd.rs")
REGISTRY = "https://registry.npmjs.org"
# The strings of a row can be on one line or on a line each
PACKAGE = re.compile(r'"((?:linux|darwin|windows)-(?:64|arm64))"(,\s*)"([0-9a-f]{64})"(,\s*)"([0-9a-f]{64})"')


def get(url):
    return subprocess.check_output(["curl", "-fsS", "--retry", "3", "--max-time", "120", url])


def stable(version):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError(f"Expected an exact stable version, got {version!r}")
    return tuple(map(int, version.split(".")))


def version_line(version):
    stable(version)
    date = datetime.strptime(version.split(".")[1], "%Y%m%d").date()
    return f"workerd {date}"


def current(source):
    wrangler = re.search(r"workerd version shipped with Wrangler ([0-9.]+)\.", source)[1]
    runtime = re.search(r'const VERSION: &str = "([0-9.]+)"', source)[1]
    packages = {p: [archive, exe] for p, _, archive, _, exe in PACKAGE.findall(source)}
    if len(packages) != int(re.search(r"; (\d+)\] = \[", source)[1]):
        raise ValueError("Unrecognized platform table")
    return wrangler, runtime, packages


def checksum(platform, version):
    name = f"@cloudflare/workerd-{platform}"
    metadata = json.loads(get(f"{REGISTRY}/{name}/{version}"))
    url = f"{REGISTRY}/{name}/-/workerd-{platform}-{version}.tgz"
    if metadata["dist"]["tarball"] != url:
        raise ValueError(f"Unexpected package URL for {name}")
    archive = get(url)
    integrity = "sha512-" + base64.b64encode(hashlib.sha512(archive).digest()).decode()
    if integrity != metadata["dist"]["integrity"]:
        raise ValueError(f"Bad registry integrity for {name}")
    member = "package/bin/workerd" + (".exe" if platform == "windows-64" else "")
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as package:
        matches = [entry for entry in package if entry.name == member]
        if len(matches) != 1 or not matches[0].isfile():
            raise ValueError(f"Expected one executable in {name}")
        with package.extractfile(matches[0]) as binary:
            digest = hashlib.file_digest(binary, "sha256").hexdigest()
    return [hashlib.sha256(archive).hexdigest(), digest]


def discover(source):
    old, runtime, packages = current(source)
    latest = json.loads(get(f"{REGISTRY}/wrangler/latest"))
    version = latest["version"]
    if stable(version) <= stable(old):
        return None
    target = latest["dependencies"]["workerd"]
    if stable(target) < stable(runtime):
        raise ValueError("Wrangler would downgrade workerd")
    version_line(target)
    hashes = {platform: checksum(platform, target) for platform in packages}
    if target == runtime and hashes != packages:
        raise ValueError("An already pinned tarball changed")
    return dict(wrangler=version, workerd=target, hashes=hashes)


def apply(candidate):
    source = SOURCE.read_text()
    old, runtime, packages = current(source)
    version, target, hashes = candidate["wrangler"], candidate["workerd"], candidate["hashes"]
    if stable(version) <= stable(old) or stable(target) < stable(runtime):
        raise ValueError("Stale candidate")
    if hashes.keys() != packages.keys() or not all(
        isinstance(pair, list) and len(pair) == 2 and all(isinstance(h, str) and re.fullmatch("[a-f0-9]{64}", h) for h in pair)
        for pair in hashes.values()
    ):
        raise ValueError("Invalid platform checksums")
    source = source.replace(f"workerd version shipped with Wrangler {old}.", f"workerd version shipped with Wrangler {version}.")
    source = source.replace(runtime, target).replace(version_line(runtime), version_line(target))
    source = PACKAGE.sub(lambda m: f'"{m[1]}"{m[2]}"{hashes[m[1]][0]}"{m[4]}"{hashes[m[1]][1]}"', source)
    source = re.sub(r"taken on \d{4}-\d\d-\d\d from", "taken from", source)
    readme = Path("README.md")
    before = f"({runtime}, the one Wrangler {old} ships)"
    if readme.read_text().count(before) != 1 or current(source) != (version, target, hashes):
        raise ValueError("Check pin locations before updating")
    SOURCE.write_text(source)
    readme.write_text(readme.read_text().replace(before, f"({target}, the one Wrangler {version} ships)"))


if __name__ == "__main__":
    if sys.argv[1:] == ["discover"]:
        pins = discover(SOURCE.read_text())
        if pins:
            print("candidate=" + json.dumps(pins, separators=(",", ":")))
        else:
            print("No newer Wrangler release", file=sys.stderr)
    elif sys.argv[1:] == ["apply"]:
        apply(json.loads(os.environ["CANDIDATE"]))
    else:
        sys.exit("usage: update-workerd.py discover | apply")
