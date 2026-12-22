"""The Cloudflare versions a Hermet release was tested against (.github/cloudflare-baseline.json, Issue #486).

  cloudflare-baseline.py capture [--previous-config X.Y.Z] [--refresh REASON] [--config-diff FILE]
      In a release pull request, after the version is set in the crates: resolve Wrangler, the workerd it ships and
      @cloudflare/config, write the snapshot, and update the workerd pin and the places that name the comparison version.
      A snapshot of this release is kept: --refresh takes new versions, and records why.
  cloudflare-baseline.py compared --run URL
      After the answers were recorded with that Wrangler (WRANGLER, HERMET_WORKERD_BIN): write down which, and where the
      results are.
  cloudflare-baseline.py check X.Y.Z      the snapshot is of this release, complete, and agrees with the repository.
                                          Asks no server
  cloudflare-baseline.py verify           the versions were the latest stable ones at the time of the snapshot, and that
                                          Wrangler ships that workerd. A later release upstream changes nothing
  cloudflare-baseline.py summary          the versions and the results, in Markdown, for the pull request

Run from the root of the repository. How a release uses it: .github/scripts/cloudflare-baseline.md.
"""
import argparse
import difflib
import hashlib
import importlib.util
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

_spec = importlib.util.spec_from_file_location("pins", Path(__file__).with_name("update-workerd.py"))
pins = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(pins)

BASELINE = Path(".github/cloudflare-baseline.json")
GUIDE = ".github/scripts/cloudflare-baseline.md"
CONFIG = "@cloudflare/config"
SUITES = ("front", "d1", "r2", "kv")
STABLE = r"[0-9]+\.[0-9]+\.[0-9]+"
ISSUE = re.compile(r"https://github\.com/[\w.-]+/[\w.-]+/issues/[0-9]+")
RESULTS = re.compile(r"https://github\.com/[\w.-]+/[\w.-]+/(actions/runs|pull|issues)/[0-9]+\S*")

# The places that name the Wrangler of the comparison: {} is its version. Other mentions of a Wrangler version say what
# was read or tried with that one, and are not changed here (capture lists them)
PLACES = [(f"crates/hermet-cli/tests/{suite}/run.sh", text) for suite, text in (
    ("front", "answers, all as Wrangler {} gave them"),
    ("d1", "against what Wrangler {}'s local D1 gave"), ("d1", "answers, all as Wrangler {}'s local D1 gave them"),
    ("r2", "against what Wrangler {}'s local R2 gave"), ("r2", "answers, all as Wrangler {}'s local R2 gave them"),
    ("kv", "against what Wrangler {}'s local KV gave"), ("kv", "answers, all as Wrangler {}'s local KV gave them"),
)] + [
    ("crates/hermet-cli/tests/front/run.sh", "# {} gave for the same public files"),
    (".github/workflows/ci.yml", "against the answers Wrangler {} gave for the same files"),
    (".github/workflows/ci.yml", "against what Wrangler {}'s local R2 gave"),
    (".github/workflows/ci.yml", "against what Wrangler {}'s local D1 and KV gave"),
    ("README.md", "(required by Wrangler {}; tested"),
    ("README.md", "and Wrangler {} (run it with `npx wrangler@{}`"),
    ("README.md", "use responses recorded with Wrangler {}."),
    ("README.md", "npx wrangler@{} dev --config"),
    ("website/src/components/guide/chapters/first.html", "npx wrangler@{} dev --config"),
    ("website/src/components/guide/chapters/setup.html", "or later and Wrangler {}<"),
]


class Problem(Exception):
    """What is wrong, and what to do about it."""


def now():
    return datetime.now(timezone.utc).replace(microsecond=0)


def moment(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00"))


def hermet_version():
    return re.search(rf'^version = "({STABLE})"$', Path("crates/hermet-cli/Cargo.toml").read_text(), re.M)[1]


def package(name):
    """The registry's metadata of a package: every version, and when each was published."""
    try:
        return json.loads(pins.get(f"{pins.REGISTRY}/{name.replace('/', '%2F')}"))
    except (subprocess.CalledProcessError, ValueError) as error:
        raise Problem(f"Could not read {name} from {pins.REGISTRY}: {error}. Nothing was decided; run it again.") from error


def latest_at(name, data, version, at):
    """`version` was the latest stable one at `at`. Later releases are not looked at."""
    if version not in data["versions"] or version not in data["time"]:
        raise Problem(f"{name} {version} is not in the registry.")
    if moment(data["time"][version]) > at:
        raise Problem(f"{name} {version} was published at {data['time'][version]}, after the snapshot was taken ({at.isoformat()}).")
    higher = [v for v, entry in data["versions"].items()
              if re.fullmatch(STABLE, v) and pins.stable(v) > pins.stable(version)
              and moment(data["time"][v]) <= at and not entry.get("deprecated")]
    if higher:
        newest = max(higher, key=pins.stable)
        raise Problem(f"{name} {version} was not the latest stable release at {at.isoformat()}: {newest} was already published. Take the snapshot again: capture --refresh.")


def ships(wrangler, version):
    """The exact workerd that this Wrangler depends on."""
    runtime = wrangler["versions"][version]["dependencies"].get("workerd", "")
    if not re.fullmatch(STABLE, runtime):
        raise Problem(f"Wrangler {version} does not name one exact stable workerd (it names {runtime!r}).")
    return runtime


def config_types(version):
    """The type declarations of @cloudflare/config: the settings of cloudflare.config.ts."""
    data = json.loads(pins.get(f"{pins.REGISTRY}/{CONFIG}/{version}"))
    archive = pins.get(data["dist"]["tarball"])
    integrity = "sha512-" + pins.base64.b64encode(hashlib.sha512(archive).digest()).decode()
    if integrity != data["dist"]["integrity"]:
        raise Problem(f"Bad registry integrity for {CONFIG} {version}.")
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        return tar.extractfile("package/dist/index.d.mts").read().decode()


def comparison_version():
    """The Wrangler version the places name now: the README's sentence on the recorded answers."""
    return re.search(rf"use responses recorded with Wrangler ({STABLE})\.", Path("README.md").read_text())[1]


def filled(text, version):
    return text.replace("{}", version)


def move_places(old, new):
    for file, text in PLACES:
        source = Path(file).read_text()
        if filled(text, old) not in source:
            raise Problem(f"{file} does not say {filled(text, old)!r}: correct it, or change PLACES in cloudflare-baseline.py.")
        Path(file).write_text(source.replace(filled(text, old), filled(text, new)))


def load():
    if not BASELINE.exists():
        return None
    try:
        return json.loads(BASELINE.read_text())
    except ValueError as error:
        raise Problem(f"{BASELINE} is not JSON: {error}") from error


def save(snapshot):
    BASELINE.write_text(json.dumps(snapshot, indent=2, ensure_ascii=False) + "\n")


def required():
    snapshot = load()
    if snapshot is None:
        raise Problem(f"{BASELINE} is missing. In the release pull request, run capture ({GUIDE}).")
    return snapshot


def capture(previous_config=None, refresh=None, config_diff=None):
    release, before = hermet_version(), load()
    same = before is not None and before.get("hermet") == release
    if same and not refresh:
        raise Problem(f"{BASELINE} already has the versions of Hermet {release}, and they are kept. To take new ones, give the reason: --refresh REASON.")
    if refresh and not same:
        raise Problem(f"There is no snapshot of Hermet {release} to refresh: run capture without --refresh.")
    # What the configuration is compared with: the version of the last release, and the same one after a refresh.
    # --previous-config is for the first snapshot only: another version would hide changes from the review
    known = before and (before["configuration_review"]["previous"] if same else before["config"]["version"])
    if known and previous_config and previous_config != known:
        raise Problem(f"The configuration is compared with {CONFIG} {known}, which {BASELINE} has, and --previous-config says {previous_config}. Run capture without --previous-config.")
    previous = known or previous_config
    if not previous:
        raise Problem(f"No earlier release has a snapshot, so the {CONFIG} version to compare with is not known: give it with --previous-config X.Y.Z.")
    at = now()
    wrangler, config = package("wrangler"), package(CONFIG)
    chosen, chosen_config = wrangler["dist-tags"]["latest"], config["dist-tags"]["latest"]
    for name, data, version in (("Wrangler", wrangler, chosen), (CONFIG, config, chosen_config)):
        pins.stable(version)
        latest_at(name, data, version, at)
    runtime = ships(wrangler, chosen)

    types = {version: config_types(version) for version in {previous, chosen_config}}
    diff = "".join(difflib.unified_diff(types[previous].splitlines(True), types[chosen_config].splitlines(True), f"{CONFIG} {previous}", f"{CONFIG} {chosen_config}"))

    # Everything is known: from here on, files are written
    source = pins.SOURCE.read_text()
    pinned, pinned_runtime, packages = pins.current(source)
    if (pinned, pinned_runtime) != (chosen, runtime):
        if pinned == chosen:
            raise Problem(f"The pin says Wrangler {chosen} ships workerd {pinned_runtime}, and it ships {runtime}: correct {pins.SOURCE} first.")
        pins.apply(dict(wrangler=chosen, workerd=runtime, hashes={p: pins.checksum(p, runtime) for p in packages}))
    recorded_with = comparison_version()
    if recorded_with != chosen:
        move_places(recorded_with, chosen)

    snapshot = {
        "hermet": release,
        "captured_at": at.isoformat().replace("+00:00", "Z"),
        "wrangler": {"version": chosen, "source": f"{pins.REGISTRY}/wrangler/{chosen}"},
        "workerd": {"version": runtime, "source": f"{pins.REGISTRY}/workerd/{runtime}"},
        "config": {"package": CONFIG, "version": chosen_config, "source": f"{pins.REGISTRY}/{CONFIG}/{chosen_config}"},
        "comparison": None,
        "configuration_review": {"previous": previous, "types_differ": bool(diff), "changes": None if diff else []},
    }
    if same:
        # What still holds is kept: results of the same pair, decisions on the same two versions
        if (before["wrangler"]["version"], before["workerd"]["version"]) == (chosen, runtime):
            snapshot["comparison"] = before["comparison"]
        if (before["config"]["version"], before["configuration_review"]["previous"]) == (chosen_config, previous):
            snapshot["configuration_review"] = before["configuration_review"]
        snapshot["refreshed"] = before.get("refreshed", []) + [{
            "reason": refresh, "replaced": {name: before[name]["version"] for name in ("wrangler", "workerd", "config")}, "captured_at": before["captured_at"]}]
    save(snapshot)

    diff_file = Path(config_diff or Path(tempfile.gettempdir()) / "cloudflare-config.diff")
    diff_file.write_text(diff)
    print(f"Hermet {release}: Wrangler {chosen}, workerd {runtime}, {CONFIG} {chosen_config}, in {BASELINE}.")
    if snapshot["comparison"] is None:
        print(f"Next: record the answers of Wrangler {chosen}, then run compared ({GUIDE}).")
    if snapshot["configuration_review"]["changes"] is None:
        print(f"Next: read what changed in the configuration since {previous}, {diff_file}, and write a decision for each relevant change in configuration_review.changes.")
    print(f"Node.js that Wrangler {chosen} asks for: {wrangler['versions'][chosen].get('engines', {}).get('node', 'not stated')} (the README and the guide name the version).")
    if recorded_with != chosen:
        rest = subprocess.run(["git", "grep", "-n", "-F", recorded_with, "--", ":!*.json", ":!*.lock"], capture_output=True, text=True).stdout.splitlines()
        if rest:
            print(f"These lines still name Wrangler {recorded_with}. They say what was read or tried with it: change one only after looking again.")
            print("\n".join("  " + line[:160] for line in rest))


def tool_version(variable, pattern):
    program = os.environ.get(variable)
    if not program:
        raise Problem(f"{variable} is not set: the path of the program the answers were recorded with.")
    printed = subprocess.check_output([program, "--version"], text=True)
    found = re.search(pattern, printed)
    if not found:
        raise Problem(f"{program} --version printed {printed.strip()!r}, which names no version.")
    return found[0]


def recorded_answers():
    answers = {}
    for suite in SUITES:
        data = Path(f"crates/hermet-cli/tests/{suite}/expected.txt").read_bytes()
        answers[suite] = {"lines": data.count(b"\n"), "sha256": hashlib.sha256(data).hexdigest()}
    return answers


def compared(run):
    snapshot = required()
    if not RESULTS.fullmatch(run):
        raise Problem(f"--run is the page with the results: a workflow run, a pull request or an Issue on GitHub (got {run!r}).")
    wrangler, runtime = snapshot["wrangler"]["version"], snapshot["workerd"]["version"]
    used = tool_version("WRANGLER", STABLE)
    if used != wrangler:
        raise Problem(f"WRANGLER is version {used}, and the snapshot has {wrangler}.")
    line = tool_version("HERMET_WORKERD_BIN", r"workerd \d{4}-\d\d-\d\d")
    if line != pins.version_line(runtime):
        raise Problem(f"HERMET_WORKERD_BIN is {line}, and the snapshot has {pins.version_line(runtime)} ({runtime}).")
    snapshot["comparison"] = {"wrangler": wrangler, "workerd": runtime, "results": run, "answers": recorded_answers()}
    save(snapshot)
    print(f"The comparison with Wrangler {wrangler} is in {BASELINE}.")


def review_problems(snapshot):
    review = snapshot["configuration_review"]
    changes = review["changes"]
    if changes is None:
        return [f"The changes of {CONFIG} from {review['previous']} to {snapshot['config']['version']} are not reviewed: write them in configuration_review.changes ({GUIDE})."]
    if not changes and review["types_differ"]:
        return [f"{CONFIG} changed between {review['previous']} and {snapshot['config']['version']}, and configuration_review.changes is empty: write at least one entry, also when no change matters to Hermet."]
    problems = []
    for number, entry in enumerate(changes, 1):
        name, decision = entry.get("change"), entry.get("decision")
        if not name:
            problems.append(f"configuration_review.changes, entry {number}: \"change\" is missing.")
        elif decision not in ("supported", "omitted", "deferred"):
            problems.append(f"configuration_review.changes, {name}: \"decision\" is supported, omitted or deferred (got {decision!r}).")
        elif decision == "omitted" and not entry.get("reason"):
            problems.append(f"configuration_review.changes, {name}: a change that is omitted needs a \"reason\".")
        elif decision == "deferred" and not ISSUE.fullmatch(entry.get("issue") or ""):
            problems.append(f"configuration_review.changes, {name}: a change that is deferred needs the \"issue\" it is deferred to (a GitHub Issue's URL).")
    return problems


def check(release):
    snapshot = required()
    if snapshot.get("hermet") != release:
        raise Problem(f"{BASELINE} is of Hermet {snapshot.get('hermet')}, not {release}: run capture in the release pull request ({GUIDE}).")
    try:
        problems = disagreements(snapshot)
    except (KeyError, TypeError, AttributeError) as error:
        raise Problem(f"{BASELINE} does not have the form capture writes ({type(error).__name__}: {error}).") from error
    if problems:
        raise Problem("\n".join(problems))
    print(f"The Cloudflare versions of Hermet {release} are recorded, compared and reviewed: Wrangler {snapshot['wrangler']['version']}, workerd {snapshot['workerd']['version']}, {CONFIG} {snapshot['config']['version']}.")


def disagreements(snapshot):
    problems = []
    wrangler, runtime = snapshot["wrangler"]["version"], snapshot["workerd"]["version"]
    moment(snapshot["captured_at"])
    pinned, pinned_runtime, _ = pins.current(pins.SOURCE.read_text())
    if (pinned, pinned_runtime) != (wrangler, runtime):
        problems.append(f"{pins.SOURCE} pins workerd {pinned_runtime} (Wrangler {pinned}), and the snapshot has workerd {runtime} (Wrangler {wrangler}). If the pin moved after the snapshot, run capture --refresh.")
    comparison = snapshot["comparison"]
    if comparison is None:
        problems.append(f"The comparison with Wrangler {wrangler} is not recorded: record the answers, then run compared ({GUIDE}).")
    else:
        if (comparison["wrangler"], comparison["workerd"]) != (wrangler, runtime):
            problems.append(f"The comparison was made with Wrangler {comparison['wrangler']} and workerd {comparison['workerd']}, and the snapshot has {wrangler} and {runtime}: record the answers again.")
        if not RESULTS.fullmatch(comparison["results"]):
            problems.append("comparison.results is not a link to the results on GitHub.")
        for suite, found in recorded_answers().items():
            if comparison["answers"].get(suite) != found:
                problems.append(f"crates/hermet-cli/tests/{suite}/expected.txt is not the file the comparison recorded: record the answers again.")
    for file, text in PLACES:
        if filled(text, wrangler) not in Path(file).read_text():
            problems.append(f"{file} does not say {filled(text, wrangler)!r}: it names another Wrangler for the comparison.")
    return problems + review_problems(snapshot)


def verify():
    snapshot = required()
    at = moment(snapshot["captured_at"])
    if at > now() + timedelta(minutes=5):
        raise Problem(f"captured_at ({snapshot['captured_at']}) is in the future.")
    wrangler, config = package("wrangler"), package(CONFIG)
    version, runtime = snapshot["wrangler"]["version"], snapshot["workerd"]["version"]
    latest_at("Wrangler", wrangler, version, at)
    latest_at(CONFIG, config, snapshot["config"]["version"], at)
    shipped = ships(wrangler, version)
    if shipped != runtime:
        raise Problem(f"Wrangler {version} ships workerd {shipped}, and the snapshot has {runtime}.")
    print(f"At {snapshot['captured_at']}, Wrangler {version} (with workerd {runtime}) and {CONFIG} {snapshot['config']['version']} were the latest stable releases.")


def summary():
    snapshot = required()
    comparison, review = snapshot["comparison"], snapshot["configuration_review"]
    print("| Component | Version |\n| --- | --- |")
    for name, key in (("Wrangler", "wrangler"), ("workerd", "workerd"), (f"`{CONFIG}`", "config")):
        print(f"| {name} | [{snapshot[key]['version']}]({snapshot[key]['source']}) |")
    print(f"\nVersions taken at {snapshot['captured_at']}. ", end="")
    print(f"[Comparison results]({comparison['results']})." if comparison else "The comparison is not recorded yet.")
    changes = review["changes"]
    print(f"\nConfiguration, compared with {review['previous']}: " + ("not reviewed yet." if changes is None else "no change." if not changes else ""))
    for entry in changes or []:
        print(f"- {entry['change']}: {entry['decision']}" + "".join(f" ({entry[key]})" for key in ("reason", "issue") if entry.get(key)))


def main(arguments):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    taking = commands.add_parser("capture")
    taking.add_argument("--previous-config")
    taking.add_argument("--refresh")
    taking.add_argument("--config-diff")
    commands.add_parser("compared").add_argument("--run", required=True)
    commands.add_parser("check").add_argument("release")
    commands.add_parser("verify")
    commands.add_parser("summary")
    given = vars(parser.parse_args(arguments))
    command = {"capture": capture, "compared": compared, "check": check, "verify": verify, "summary": summary}[given.pop("command")]
    try:
        command(**given)
    except (Problem, ValueError, subprocess.CalledProcessError) as problem:
        sys.exit(str(problem))


if __name__ == "__main__":
    main(sys.argv[1:])
