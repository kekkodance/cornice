"""Update Cornice release versions and detect whether core needs a bump."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys

SEMVER_RE = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?")
CARGO_VER_RE = re.compile(r'(?m)^name = "cornice"\nversion = "([^"]+)"$')


def read_cargo_version(path: Path) -> str:
    matches = CARGO_VER_RE.findall(path.read_text(encoding="utf-8"))
    if len(matches) != 1:
        raise SystemExit(f"Could not identify the Cornice version in {path}")
    return matches[0]


def should_bump_core(prev_tag: str, force: bool = False) -> bool:
    if force or not prev_tag:
        return True

    diff = subprocess.run(
        ["git", "diff", "--quiet", prev_tag, "HEAD", "--", "core/"],
        check=False,
    )
    if diff.returncode != 0:
        return True

    spec = json.loads(Path("components.json").read_text(encoding="utf-8"))
    core_ver = spec["components"]["core"]["version"]
    for cargo_path in (Path("core/Cargo.toml"), Path("core/Cargo.lock")):
        if read_cargo_version(cargo_path) != core_ver:
            return True

    prev_spec_res = subprocess.run(
        ["git", "show", f"{prev_tag}:components.json"],
        capture_output=True,
        text=True,
        check=False,
    )
    if prev_spec_res.returncode != 0:
        return True
    prev_spec = json.loads(prev_spec_res.stdout)
    prev_pc = prev_spec.get("components", {}).get("passtrue", {}).get("pc_companion_version")
    cur_pc = spec.get("components", {}).get("passtrue", {}).get("pc_companion_version")
    if prev_pc != cur_pc:
        return True

    return False


def set_release_version(version: str, keep_core_version: bool = False) -> None:
    if not SEMVER_RE.fullmatch(version):
        raise SystemExit("Expected a release version without the v prefix")

    metadata = Path("components.json")
    spec = json.loads(metadata.read_text(encoding="utf-8"))
    files = {}

    if keep_core_version:
        core_ver = spec["components"]["core"]["version"]
        for path in (Path("core/Cargo.toml"), Path("core/Cargo.lock")):
            cargo_ver = read_cargo_version(path)
            if cargo_ver != core_ver:
                raise SystemExit(
                    f"{path} version ({cargo_ver}) does not match components.json core version ({core_ver})"
                )
    else:
        for path in (Path("core/Cargo.toml"), Path("core/Cargo.lock")):
            text, count = CARGO_VER_RE.subn(
                f'name = "cornice"\nversion = "{version}"',
                path.read_text(encoding="utf-8"),
            )
            if count != 1:
                raise SystemExit(f"Could not identify the Cornice version in {path}")
            files[path] = text
        spec["components"]["core"]["version"] = version

    spec["cornice_version"] = version
    files[metadata] = json.dumps(spec, indent=2) + "\n"
    for path, text in files.items():
        path.write_bytes(text.encode("utf-8"))


def main(argv: list[str]) -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("version", nargs="?", help="Release version without the v prefix")
    parser.add_argument(
        "--keep-core-version",
        action="store_true",
        help="Update cornice_version only without bumping core/Cargo.toml or components.core.version",
    )
    parser.add_argument(
        "--check-core-bump",
        action="store_true",
        help="Exit 0 if core should be bumped/rebuilt since --prev-tag, else exit 1",
    )
    parser.add_argument("--prev-tag", default="", help="Previous release tag for --check-core-bump")
    parser.add_argument("--force", action="store_true", help="Force core bump when checking")
    args = parser.parse_args(argv)

    if args.check_core_bump:
        raise SystemExit(0 if should_bump_core(args.prev_tag, force=args.force) else 1)

    if not args.version:
        parser.error("version is required unless --check-core-bump is set")
    set_release_version(args.version, keep_core_version=args.keep_core_version)


if __name__ == "__main__":
    main(sys.argv[1:])
