"""Suggest a stable fhl release. Only the read-only job downloads release assets."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.request import urlopen

ACTION = Path(".github/actions/hermet-tools/action.yml")
README = Path("README.md")
UPSTREAM = "toshi-kuji/fasthighlight"
STABLE = re.compile(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
SHA256 = re.compile("[0-9a-f]{64}")


def pin():
    versions = re.findall(r"^ +FHL_VERSION: (v\S+)$", ACTION.read_text(), re.M)
    if len(versions) != 1 or not STABLE.fullmatch(versions[0]):
        raise ValueError("expected one stable FHL_VERSION in hermet-tools")
    return versions[0]


def number(tag):
    return tuple(map(int, STABLE.fullmatch(tag).groups()))


def latest():
    # Read every page. Releases may be published out of version order.
    result = subprocess.run(["gh", "api", "--paginate", f"repos/{UPSTREAM}/releases",
                             "--jq", ".[] | @json"], check=True, text=True, stdout=subprocess.PIPE)
    versions = []
    for line in result.stdout.splitlines():
        release = json.loads(line)
        tag = release["tag_name"]
        if not release["draft"] and not release["prerelease"] and STABLE.fullmatch(tag):
            versions.append(tag)
    if not versions:
        raise ValueError("no stable fhl releases returned")
    return max(versions, key=number)


def download(version, filename):
    url = f"https://github.com/{UPSTREAM}/releases/download/{version}/{filename}"
    with urlopen(url, timeout=45) as response:
        data = response.read(32 * 1024 * 1024 + 1)
        if not data or len(data) > 32 * 1024 * 1024:
            raise ValueError(f"unexpected size for {filename}")
        return data


def verify(version):
    filename = f"fhl_{version}_linux_amd64.tar.gz"
    sums = download(version, "SHA256SUMS").decode().splitlines()
    entries = [line.split() for line in sums if line.endswith(filename)]
    if len(entries) != 1 or entries[0][1:] != [filename]:
        raise ValueError(f"expected one checksum for {filename}")
    digest = entries[0][0]
    if hashlib.sha256(download(version, filename)).hexdigest() != digest:
        raise ValueError(f"checksum mismatch for {filename}")
    return digest


def apply(version, digest):
    current = pin()
    if not STABLE.fullmatch(version) or number(version) <= number(current) or not SHA256.fullmatch(digest):
        raise ValueError("expected a newer stable fhl release and SHA-256")
    action = ACTION.read_text()
    readme = README.read_text()
    old_hashes = re.findall(r"^ +FHL_SHA256: ([0-9a-f]{64})$", action, re.M)
    if len(old_hashes) != 1:
        raise ValueError("expected one pinned fhl digest")
    for old, new in [(f"FHL_VERSION: {current}", f"FHL_VERSION: {version}"),
                     (f"FHL_SHA256: {old_hashes[0]}", f"FHL_SHA256: {digest}"),
                     (f"fhl_{current}_linux_amd64.tar.gz", f"fhl_{version}_linux_amd64.tar.gz")]:
        if action.count(old) != 1:
            raise ValueError(f"expected one occurrence of {old} in hermet-tools")
        action = action.replace(old, new)
    if readme.count(f"fhl ({current})") != 1:
        raise ValueError("README fhl version differs from hermet-tools")
    ACTION.write_text(action)
    README.write_text(readme.replace(f"fhl ({current})", f"fhl ({version})"))


if __name__ == "__main__":
    if sys.argv[1:] == ["discover"]:
        current, version = pin(), latest()
        if number(version) > number(current):
            digest = verify(version)
            print(f"version={version}")
            print(f"sha256={digest}")
        else:
            print(f"fhl {current} is current (latest stable release {version}).", file=sys.stderr)
    elif sys.argv[1:] == ["apply"]:
        apply(os.environ["VERSION"], os.environ["SHA256"])
    else:
        raise SystemExit("usage: update-fhl.py discover | apply")
