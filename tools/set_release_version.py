"""Update all sources of the core version before building and tagging Cornice."""
import json
from pathlib import Path
import re
import sys


def main(version: str) -> None:
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?", version):
        raise SystemExit("Expected a release version without the v prefix")
    files = {}
    for path in (Path("core/Cargo.toml"), Path("core/Cargo.lock")):
        text, count = re.subn(
            r'(?m)^name = "cornice"\nversion = "[^"]+"$',
            f'name = "cornice"\nversion = "{version}"',
            path.read_text(encoding="utf-8"),
        )
        if count != 1:
            raise SystemExit(f"Could not identify the Cornice version in {path}")
        files[path] = text

    metadata = Path("components.json")
    spec = json.loads(metadata.read_text(encoding="utf-8"))
    spec["cornice_version"] = version
    spec["components"]["core"]["version"] = version
    files[metadata] = json.dumps(spec, indent=2) + "\n"
    for path, text in files.items():
        path.write_bytes(text.encode("utf-8"))


if __name__ == "__main__":
    main(sys.argv[1])
