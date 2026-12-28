#!/usr/bin/env python3
"""Generate signed-ready manifest.json and SHA256SUMS.txt for a Cornice release."""

import argparse
import hashlib
import json
import subprocess
from pathlib import Path

COMPONENT_PATHS = {
    "core": ["core/"],
    "rechargeables": ["modules/rechargeables/"],
    "passtrue": ["modules/passtrue/"],
    "slo": ["modules/slo/"],
    "fixdacsleep": ["modules/fixdacsleep/"],
    "cheapdac": ["modules/cheapdac/"],
}

EXTRA_RELEASE_FILES = [
    "cornice-passtrue-pc.zip",
    "install.sh",
    "uninstall.sh",
    "status.sh",
]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def git_component_summary(prev_tag: str, cur_ref: str, paths: list[str]) -> str:
    if not paths:
        return ""
    rev_range = f"{prev_tag}..{cur_ref}" if prev_tag else cur_ref
    cmd = [
        "git",
        "log",
        rev_range,
        "--no-merges",
        "--pretty=format:%s",
        "-n",
        "3",
        "--",
        *paths,
    ]
    res = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if res.returncode != 0:
        return ""
    lines = [
        ln.strip()
        for ln in res.stdout.splitlines()
        if ln.strip() and not ln.strip().startswith("Bump crate version to ")
    ]
    return "; ".join(lines[:2])


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--prev-tag", default="")
    parser.add_argument("--dist", default="dist")
    parser.add_argument("--components", default="components.json")
    args = parser.parse_args()

    dist_dir = Path(args.dist)
    spec = json.loads(Path(args.components).read_text(encoding="utf-8"))
    if args.tag != "v" + spec["cornice_version"] or spec["components"]["core"]["version"] != spec["cornice_version"]:
        raise SystemExit("Release tag, core version and cornice_version must agree")
    comps_out = {}

    artifact_order = ["manifest.json"]
    for cid, meta in spec["components"].items():
        artifact = meta["artifact"]
        art_path = dist_dir / artifact
        if not art_path.is_file():
            raise SystemExit(f"Missing release artifact: {art_path}")
        digest = sha256_file(art_path)
        entry = {
            "name": meta["name"],
            "version": meta["version"],
            "artifact": artifact,
            "sha256": digest,
            "restart": meta["restart"],
            "scope": meta["scope"],
            "summary": git_component_summary(
                args.prev_tag, args.tag, COMPONENT_PATHS.get(cid, [])
            ),
        }
        if "pc_companion_version" in meta:
            entry["pc_companion_version"] = meta["pc_companion_version"]
        comps_out[cid] = entry
        artifact_order.append(artifact)

    manifest = {
        "schema": 1,
        "tag": args.tag,
        "repo": args.repo.lower(),
        "components": comps_out,
    }
    manifest_path = dist_dir / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    for extra in EXTRA_RELEASE_FILES:
        if not (dist_dir / extra).is_file():
            raise SystemExit(f"Missing release artifact: {dist_dir / extra}")
        artifact_order.append(extra)

    lines = [f"# cornice {args.repo.lower()} {args.tag}"]
    seen = set()
    for name in artifact_order:
        if name in seen:
            continue
        seen.add(name)
        p = dist_dir / name
        if p.is_file():
            lines.append(f"{sha256_file(p)}  {name}")

    sums_path = dist_dir / "SHA256SUMS.txt"
    sums_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"Wrote {manifest_path} and {sums_path} ({len(lines) - 1} files).")


if __name__ == "__main__":
    main()
