#!/usr/bin/env python3
"""Update the signed Cornice component catalog from a single-component or full release manifest."""

import argparse
import json
import re
from pathlib import Path

SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")
SEMVER_RE = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$")


def parse_semver(raw: str):
    m = SEMVER_RE.fullmatch(raw.strip())
    if not m:
        return None
    major, minor, patch = int(m.group(1)), int(m.group(2)), int(m.group(3))
    pre_raw = m.group(4)
    if not pre_raw:
        return (major, minor, patch, 1, ())
    pre_parts = []
    for part in pre_raw.split("."):
        if part.isdigit():
            pre_parts.append((0, int(part), ""))
        else:
            pre_parts.append((1, 0, part))
    return (major, minor, patch, 0, tuple(pre_parts))


def is_semver_newer_or_equal(cand: str, existing: str) -> bool:
    c = parse_semver(cand)
    e = parse_semver(existing)
    if c is None or e is None:
        return cand != existing
    return c >= e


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
    parser.add_argument(
        "--only-if-newer",
        action="store_true",
        help="Only replace existing catalog components when the manifest version is >= existing SemVer",
    )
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
    rel_component = release_manifest.get("component", "all")
    for cid, entry in release_manifest["components"].items():
        if args.only_if_newer and cid in existing_comps:
            if not is_semver_newer_or_equal(entry["version"], existing_comps[cid]["version"]):
                continue
        copied = dict(entry)
        copied["tag"] = rel_tag
        existing_comps[cid] = copied

    ordered = {}
    require_all = (rel_component == "all") or (not cat_path.is_file() and not args.seed_manifest)
    for cid in expected_ids:
        if cid not in existing_comps:
            if require_all:
                raise SystemExit(
                    f"Catalog is missing component '{cid}'. Publish an 'all' release or pass --seed-manifest."
                )
            continue
        validate_entry(cid, existing_comps[cid])
        ordered[cid] = existing_comps[cid]
    if "core" not in ordered:
        raise SystemExit("Catalog is missing required component 'core'.")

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
