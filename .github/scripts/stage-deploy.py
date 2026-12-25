"""Copy deploy inputs from a separate download into a fresh site checkout."""
import argparse
from pathlib import Path
import shutil
import stat


def allowed(path, is_dir, fonts):
    if path in (Path("build"), Path(".hermet"), Path(".hermet/public")):
        return is_dir
    if Path("build") in path.parents or Path(".hermet/public") in path.parents:
        return True
    if fonts:
        if path in (Path("static"), Path("static/fonts")):
            return is_dir
        if path.parent == Path("static/fonts") and path.suffix == ".woff2":
            return not is_dir
    return path == Path(".hermet/build-record.json") and not is_dir


def stage(download, fonts):
    # Check the whole download before copying. Keep the checkout's configuration
    # and never import a config runner alongside the public files and record.
    def validate(directory):
        for entry in directory.iterdir():
            path = entry.relative_to(download)
            info = entry.lstat()
            is_dir = stat.S_ISDIR(info.st_mode)
            regular = stat.S_ISREG(info.st_mode) and info.st_nlink == 1
            if not (is_dir or regular) or not allowed(path, is_dir, fonts):
                raise SystemExit(f"Unexpected deploy artifact entry: {str(path)!r}")
            if is_dir:
                validate(entry)

    if download.is_symlink() or not download.is_dir():
        raise SystemExit("Expected a deploy artifact directory")
    validate(download)
    for required in ("build/index.js", ".hermet/build-record.json"):
        if not (download / required).is_file():
            raise SystemExit(f"Missing deploy artifact file: {required}")

    # The site may have no public files. The CLI checks the record against the
    # actual Worker, public files and checkout configuration before uploading.
    trees = ["build"]
    if (download / ".hermet/public").is_dir():
        trees.append(".hermet/public")
    if fonts:
        if Path("static").is_symlink() or not (download / "static/fonts").is_dir():
            raise SystemExit("Expected a static/fonts directory for the law sample")
        trees.append("static/fonts")

    Path(".hermet").mkdir()
    for tree in trees:
        shutil.copytree(download / tree, tree, copy_function=shutil.copyfile)
    shutil.copyfile(download / ".hermet/build-record.json", ".hermet/build-record.json")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("download", type=Path)
    parser.add_argument("--fonts", action="store_true", help="also stage the law sample's WOFF2 files")
    args = parser.parse_args()
    stage(args.download, args.fonts)
