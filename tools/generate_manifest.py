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
    "laser-first": ["modules/laser-first/"],
    "passtrue": ["modules/passtrue/"],
    "slo": ["modules/slo/"],
    "fixdacsleep": ["modules/fixdacsleep/"],
    "cheapdac": ["modules/cheapdac/"],
    "arcturus-tweaks": ["modules/arcturus-tweaks/"],
    "fresh-paint": ["modules/fresh-paint/"],
}

CORE_EXTRA_FILES = [
    "install.sh",
    "uninstall.sh",
    "status.sh",
]

PASSTRUE_PC_ASSET = "cornice-passtrue-pc.zip"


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
        if ln.strip()
        and not ln.strip().startswith("Bump crate version to ")
        and not ln.strip().startswith("Release ")
    ]
    return "; ".join(lines[:2])


def expected_tag_for(component: str, spec: dict) -> str:
    if component in ("core", "all"):
        return "v" + spec["cornice_version"]
    return f"{component}-v{spec['components'][component]['version']}"


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--component", default="all")
    parser.add_argument("--prev-tag", default="")
    parser.add_argument("--dist", default="dist")
    parser.add_argument("--components", default="components.json")
    args = parser.parse_args()

    dist_dir = Path(args.dist)
    spec = json.loads(Path(args.components).read_text(encoding="utf-8"))
    all_comps = spec["components"]
    if args.component != "all" and args.component not in all_comps:
        raise SystemExit(f"Unknown component: {args.component}")

    expected_tag = expected_tag_for(args.component, spec)
    if args.tag != expected_tag:
        raise SystemExit(
            f"Release tag ({args.tag}) does not match expected tag ({expected_tag}) for component '{args.component}'"
        )
    if args.component in ("core", "all") and all_comps["core"]["version"] != spec["cornice_version"]:
        raise SystemExit("Core version and cornice_version must agree for core/all releases")

    selected_ids = list(all_comps.keys()) if args.component == "all" else [args.component]
    comps_out = {}
    artifact_order = ["manifest.json"]
    extra_files = []

    for cid in selected_ids:
        meta = all_comps[cid]
        artifact = meta["artifact"]
        art_path = dist_dir / artifact
        if not art_path.is_file():
            raise SystemExit(f"Missing release artifact: {art_path}")
        digest = sha256_file(art_path)
        entry = {
            "name": meta["name"],
            "version": meta["version"],
            "tag": args.tag,
            "artifact": artifact,
            "sha256": digest,
            "restart": meta["restart"],
            "scope": meta["scope"],
            "summary": git_component_summary(
                args.prev_tag, "HEAD", COMPONENT_PATHS.get(cid, [])
            ),
        }
        if "pc_companion_version" in meta:
            entry["pc_companion_version"] = meta["pc_companion_version"]
            pc_path = dist_dir / PASSTRUE_PC_ASSET
            if not pc_path.is_file():
                raise SystemExit(f"Missing release artifact: {pc_path}")
            entry["pc_companion_artifact"] = PASSTRUE_PC_ASSET
            entry["pc_companion_sha256"] = sha256_file(pc_path)
            extra_files.append(PASSTRUE_PC_ASSET)
        comps_out[cid] = entry
        artifact_order.append(artifact)

    if args.component in ("core", "all"):
        extra_files.extend(CORE_EXTRA_FILES)

    manifest = {
        "schema": 1,
        "tag": args.tag,
        "repo": args.repo.lower(),
        "component": args.component,
        "components": comps_out,
    }
    manifest_path = dist_dir / "manifest.json"
    manifest_path.write_bytes((json.dumps(manifest, indent=2) + "\n").encode("utf-8"))

    for extra in extra_files:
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
    sums_path.write_bytes(("\n".join(lines) + "\n").encode("utf-8"))
    print(f"Wrote {manifest_path} and {sums_path} ({len(lines) - 1} files).")


if __name__ == "__main__":
    main()
