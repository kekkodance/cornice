"""Update Cornice release versions for either Core, a single module, or all components."""
import argparse
import json
from pathlib import Path
import re
import sys

SEMVER_RE = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?")
CARGO_VER_RE = re.compile(r'(?m)^name = "cornice"\nversion = "([^"]+)"$')


def read_cargo_version(path: Path) -> str:
    matches = CARGO_VER_RE.findall(path.read_text(encoding="utf-8"))
    if len(matches) != 1:
        raise SystemExit(f"Could not identify the Cornice version in {path}")
    return matches[0]


def set_release_version(version: str, component: str = "all") -> None:
    if not SEMVER_RE.fullmatch(version):
        raise SystemExit("Expected a release version without the v prefix")

    metadata = Path("components.json")
    spec = json.loads(metadata.read_text(encoding="utf-8"))
    components = spec["components"]
    if component != "all" and component not in components:
        raise SystemExit(f"Unknown component '{component}'")

    files = {}
    if component in ("core", "all"):
        for path in (Path("core/Cargo.toml"), Path("core/Cargo.lock")):
            text, count = CARGO_VER_RE.subn(
                f'name = "cornice"\nversion = "{version}"',
                path.read_text(encoding="utf-8"),
            )
            if count != 1:
                raise SystemExit(f"Could not identify the Cornice version in {path}")
            files[path] = text
        spec["cornice_version"] = version
        components["core"]["version"] = version
    else:
        components[component]["version"] = version

    files[metadata] = json.dumps(spec, indent=2) + "\n"
    for path, text in files.items():
        path.write_bytes(text.encode("utf-8"))


def main(argv: list[str]) -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("version", help="Release version without the v prefix")
    parser.add_argument(
        "--component",
        default="all",
        help="Component to bump (core, rechargeables, laser-first, passtrue, slo, fixdacsleep, cheapdac, arcturus-tweaks, fresh-paint, or all)",
    )
    args = parser.parse_args(argv)
    set_release_version(args.version, component=args.component)


if __name__ == "__main__":
    main(sys.argv[1:])
