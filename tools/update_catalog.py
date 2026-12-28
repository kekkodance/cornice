#!/usr/bin/env python3
"""Update the signed Cornice component catalog from a single-component or full release manifest."""

import argparse
import json
import re
from pathlib import Path

SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")


def validate_entry(cid: str, entry: dict) -> None:
    for key in ("name", "version", "tag", "artifact", "sha256", "restart", "scope"):
        val = entry.get(key)
        if not isinstance(val, str) or not val:
            raise SystemExit(f"Catalog component '{cid}' missing required field '{key}'")
    if not SHA256_RE.fullmatch(entry["sha256"]):
        raise SystemExit(f"Catalog component '{cid}' has invalid sha256")
    if "pc_companion_version" in entry:
        if not entry.get("pc_companion_artifact") or not SHA256_RE.fullmatch(
            entry.get("pc_companion_sha256", "")
        ):
            raise SystemExit(
                f"Catalog component '{cid}' missing valid pc_companion_artifact/pc_companion_sha256"
            )


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--catalog", required=True, help="Path to catalog.json or catalog-prerelease.json")
    parser.add_argument("--manifest", required=True, help="Path to dist/manifest.json")
    parser.add_argument("--repo", required=True)
    parser.add_argument("--channel", choices=("stable", "prerelease"), required=True)
    parser.add_argument("--components", default="components.json")
    parser.add_argument(
        "--seed-manifest",
        default="",
        help="Optional full manifest.json to seed missing components on first catalog creation",
    )
    parser.add_argument("--seed-pc-sha256", default="", help="Optional PC companion SHA-256 for seeded manifest")
    args = parser.parse_args()

    repo = args.repo.lower()
    cat_path = Path(args.catalog)
    spec = json.loads(Path(args.components).read_text(encoding="utf-8"))
    expected_ids = list(spec["components"].keys())

    if cat_path.is_file():
        catalog = json.loads(cat_path.read_text(encoding="utf-8"))
        if catalog.get("schema") != 2:
            raise SystemExit(f"Unsupported existing catalog schema: {catalog.get('schema')}")
        if str(catalog.get("repo", "")).lower() != repo:
            raise SystemExit("Existing catalog repo mismatch")
        if catalog.get("channel") != args.channel:
            raise SystemExit("Existing catalog channel mismatch")
        existing_comps = catalog.get("components", {})
    else:
        existing_comps = {}
        if args.seed_manifest:
            seed = json.loads(Path(args.seed_manifest).read_text(encoding="utf-8"))
            seed_tag = seed["tag"]
            for cid, entry in seed["components"].items():
                copied = dict(entry)
                copied.setdefault("tag", seed_tag)
                if cid == "passtrue" and args.seed_pc_sha256:
                    copied.setdefault("pc_companion_artifact", "cornice-passtrue-pc.zip")
                    copied.setdefault("pc_companion_sha256", args.seed_pc_sha256)
                existing_comps[cid] = copied

    release_manifest = json.loads(Path(args.manifest).read_text(encoding="utf-8"))
    rel_tag = release_manifest["tag"]
    for cid, entry in release_manifest["components"].items():
        copied = dict(entry)
        copied["tag"] = rel_tag
        existing_comps[cid] = copied

    ordered = {}
    for cid in expected_ids:
        if cid not in existing_comps:
            raise SystemExit(
                f"Catalog is missing component '{cid}'. Publish an 'all' release or pass --seed-manifest."
            )
        validate_entry(cid, existing_comps[cid])
        ordered[cid] = existing_comps[cid]

    out = {
        "schema": 2,
        "repo": repo,
        "channel": args.channel,
        "components": ordered,
    }
    cat_path.write_bytes((json.dumps(out, indent=2) + "\n").encode("utf-8"))
    print(f"Updated {cat_path} ({len(ordered)} components, channel={args.channel}).")


if __name__ == "__main__":
    main()
