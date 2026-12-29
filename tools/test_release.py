"""Exercise per-component and full release metadata, packaging, and catalog updates."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class ReleaseTests(unittest.TestCase):
    def test_companion(self):
        spec = json.loads((ROOT / "components.json").read_bytes())["components"]["passtrue"]
        version = spec["pc_companion_version"]
        header = (ROOT / "modules/passtrue/version.h").read_text()
        self.assertIn(f'#define PASSTRUE_VERSION_STR "{spec["version"]}"', header)
        self.assertIn(f'#define PASSTRUE_FILE_VERSION_STR "{version}.0"', header)
        self.assertIn(f'#define PASSTRUE_FILE_VERSION {version.replace(".", ",")},0', header)
        key = (ROOT / ".github/release-signing.pub").read_text().strip()
        self.assertTrue(key.startswith("ssh-ed25519 "))
        self.assertIn(key, (ROOT / "install-passtrue-pc.ps1").read_text())

    def test_full_package_and_catalog_lifecycle(self):
        with tempfile.TemporaryDirectory() as work:
            folder = Path(work)
            (folder / "core").mkdir()
            for name in ("core/Cargo.toml", "core/Cargo.lock", "components.json"):
                shutil.copyfile(ROOT / name, folder / name)

            # 1. Full 'all' release (e.g. v0.2.0)
            version = "1.2.3-rc.4"
            subprocess.run(
                [sys.executable, ROOT / "tools/set_release_version.py", "--component", "all", version],
                cwd=folder,
                check=True,
            )
            for name in ("core/Cargo.toml", "core/Cargo.lock"):
                self.assertIn(f'version = "{version}"', (folder / name).read_text())

            dist = folder / "dist"
            dist.mkdir()
            spec = json.loads((folder / "components.json").read_bytes())
            files = [c["artifact"] for c in spec["components"].values()]
            files += ["install.sh", "uninstall.sh", "status.sh", "cornice-passtrue-pc.zip"]
            for name in files:
                (dist / name).write_bytes(name.encode())

            def generate(tag, component="all"):
                return subprocess.run(
                    [
                        sys.executable,
                        ROOT / "tools/generate_manifest.py",
                        "--repo",
                        "kekkodance/cornice",
                        "--component",
                        component,
                        "--tag",
                        tag,
                    ],
                    cwd=folder,
                    capture_output=True,
                    text=True,
                )

            self.assertNotEqual(generate("v0.0.1").returncode, 0)
            result = generate("v" + version, "all")
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = json.loads((dist / "manifest.json").read_bytes())
            self.assertEqual(manifest["components"]["core"]["version"], version)
            self.assertEqual(manifest["components"]["core"]["tag"], "v" + version)
            self.assertEqual(
                manifest["components"]["passtrue"]["pc_companion_artifact"],
                "cornice-passtrue-pc.zip",
            )
            sums = (dist / "SHA256SUMS.txt").read_text().splitlines()
            self.assertEqual(sums[0], f"# cornice kekkodance/cornice v{version}")
            self.assertCountEqual([line[66:] for line in sums[1:]], ["manifest.json", *files])

            # Build initial catalog.json from full release
            cat_path = folder / "catalog.json"
            subprocess.run(
                [
                    sys.executable,
                    ROOT / "tools/update_catalog.py",
                    "--catalog",
                    str(cat_path),
                    "--manifest",
                    str(dist / "manifest.json"),
                    "--repo",
                    "kekkodance/cornice",
                    "--channel",
                    "stable",
                ],
                cwd=folder,
                check=True,
            )
            cat1 = json.loads(cat_path.read_bytes())
            self.assertEqual(cat1["schema"], 2)
            self.assertEqual(cat1["components"]["core"]["tag"], "v" + version)
            self.assertEqual(cat1["components"]["slo"]["tag"], "v" + version)

            # 2. Single-module SLO release (slo-v0.1.9) must NOT touch core version or tag
            subprocess.run(
                [sys.executable, ROOT / "tools/set_release_version.py", "--component", "slo", "0.1.9"],
                cwd=folder,
                check=True,
            )
            for name in ("core/Cargo.toml", "core/Cargo.lock"):
                self.assertIn(f'version = "{version}"', (folder / name).read_text())
            shutil.rmtree(dist)
            dist.mkdir()
            (dist / "cornice-slo.tar.gz").write_bytes(b"new-slo-tarball")

            slo_res = generate("slo-v0.1.9", "slo")
            self.assertEqual(slo_res.returncode, 0, slo_res.stderr)
            slo_manifest = json.loads((dist / "manifest.json").read_bytes())
            self.assertEqual(list(slo_manifest["components"].keys()), ["slo"])
            self.assertEqual(slo_manifest["components"]["slo"]["tag"], "slo-v0.1.9")
            slo_sums = (dist / "SHA256SUMS.txt").read_text().splitlines()
            self.assertEqual(slo_sums[0], "# cornice kekkodance/cornice slo-v0.1.9")
            self.assertCountEqual(
                [line[66:] for line in slo_sums[1:]],
                ["manifest.json", "cornice-slo.tar.gz"],
            )

            subprocess.run(
                [
                    sys.executable,
                    ROOT / "tools/update_catalog.py",
                    "--catalog",
                    str(cat_path),
                    "--manifest",
                    str(dist / "manifest.json"),
                    "--repo",
                    "kekkodance/cornice",
                    "--channel",
                    "stable",
                ],
                cwd=folder,
                check=True,
            )
            cat2 = json.loads(cat_path.read_bytes())
            self.assertEqual(cat2["components"]["core"]["version"], version)
            self.assertEqual(cat2["components"]["core"]["tag"], "v" + version)
            self.assertEqual(cat2["components"]["slo"]["version"], "0.1.9")
            self.assertEqual(cat2["components"]["slo"]["tag"], "slo-v0.1.9")
            self.assertNotEqual(
                cat2["components"]["slo"]["sha256"],
                cat1["components"]["slo"]["sha256"],
            )
            self.assertEqual(
                cat2["components"]["rechargeables"],
                cat1["components"]["rechargeables"],
            )

            # 3. Core-only release (v1.2.4) only ships core + scripts and keeps SLO at slo-v0.1.9
            subprocess.run(
                [sys.executable, ROOT / "tools/set_release_version.py", "--component", "core", "1.2.4"],
                cwd=folder,
                check=True,
            )
            shutil.rmtree(dist)
            dist.mkdir()
            for name in ("cornice", "install.sh", "uninstall.sh", "status.sh"):
                (dist / name).write_bytes(f"v1.2.4-{name}".encode())

            core_res = generate("v1.2.4", "core")
            self.assertEqual(core_res.returncode, 0, core_res.stderr)
            core_sums = (dist / "SHA256SUMS.txt").read_text().splitlines()
            self.assertCountEqual(
                [line[66:] for line in core_sums[1:]],
                ["manifest.json", "cornice", "install.sh", "uninstall.sh", "status.sh"],
            )
            subprocess.run(
                [
                    sys.executable,
                    ROOT / "tools/update_catalog.py",
                    "--catalog",
                    str(cat_path),
                    "--manifest",
                    str(dist / "manifest.json"),
                    "--repo",
                    "kekkodance/cornice",
                    "--channel",
                    "stable",
                ],
                cwd=folder,
                check=True,
            )
            cat3 = json.loads(cat_path.read_bytes())
            self.assertEqual(cat3["components"]["core"]["tag"], "v1.2.4")
            self.assertEqual(cat3["components"]["core"]["version"], "1.2.4")
            self.assertEqual(cat3["components"]["slo"]["tag"], "slo-v0.1.9")

            # 4. --only-if-newer merges newer stable releases into catalog-prerelease.json without downgrading newer RCs
            pre_cat = folder / "catalog-prerelease.json"
            pre_data = json.loads(cat_path.read_bytes())
            pre_data["channel"] = "prerelease"
            pre_data["components"]["core"]["version"] = "1.2.4-rc.1"
            pre_data["components"]["core"]["tag"] = "v1.2.4-rc.1"
            pre_data["components"]["slo"]["version"] = "0.2.0-rc.1"
            pre_data["components"]["slo"]["tag"] = "slo-v0.2.0-rc.1"
            pre_cat.write_bytes((json.dumps(pre_data, indent=2) + "\n").encode())
            subprocess.run(
                [
                    sys.executable,
                    ROOT / "tools/update_catalog.py",
                    "--catalog",
                    str(pre_cat),
                    "--manifest",
                    str(dist / "manifest.json"),
                    "--repo",
                    "kekkodance/cornice",
                    "--channel",
                    "prerelease",
                    "--only-if-newer",
                ],
                cwd=folder,
                check=True,
            )
            pre_after = json.loads(pre_cat.read_bytes())
            self.assertEqual(pre_after["components"]["core"]["version"], "1.2.4")
            self.assertEqual(pre_after["components"]["core"]["tag"], "v1.2.4")
            self.assertEqual(pre_after["components"]["slo"]["version"], "0.2.0-rc.1")
            self.assertEqual(pre_after["components"]["slo"]["tag"], "slo-v0.2.0-rc.1")

            # Missing artifact still fails loudly
            (dist / "status.sh").unlink()
            self.assertIn("Missing release artifact", generate("v1.2.4", "core").stderr)

            # 5. Updating an existing catalog with a single-component release succeeds even if a newer
            # unreleased component was added to components.json, and releasing that component adds it.
            cat_partial = folder / "catalog-partial.json"
            partial_data = json.loads(cat_path.read_bytes())
            partial_data["components"].pop("fresh-paint", None)
            cat_partial.write_bytes((json.dumps(partial_data, indent=2) + "\n").encode())
            (dist / "status.sh").write_bytes(b"v1.2.4-status.sh")
            self.assertEqual(generate("v1.2.4", "core").returncode, 0)
            subprocess.run(
                [
                    sys.executable,
                    ROOT / "tools/update_catalog.py",
                    "--catalog",
                    str(cat_partial),
                    "--manifest",
                    str(dist / "manifest.json"),
                    "--repo",
                    "kekkodance/cornice",
                    "--channel",
                    "stable",
                ],
                cwd=folder,
                check=True,
            )
            partial_after_core = json.loads(cat_partial.read_bytes())
            self.assertNotIn("fresh-paint", partial_after_core["components"])
            self.assertEqual(partial_after_core["components"]["core"]["version"], "1.2.4")

            shutil.rmtree(dist)
            dist.mkdir()
            (dist / "libcornice_fresh_paint.so").write_bytes(b"fresh-paint-so")
            fp_res = generate("fresh-paint-v0.1.0", "fresh-paint")
            self.assertEqual(fp_res.returncode, 0, fp_res.stderr)
            subprocess.run(
                [
                    sys.executable,
                    ROOT / "tools/update_catalog.py",
                    "--catalog",
                    str(cat_partial),
                    "--manifest",
                    str(dist / "manifest.json"),
                    "--repo",
                    "kekkodance/cornice",
                    "--channel",
                    "stable",
                ],
                cwd=folder,
                check=True,
            )
            partial_after_fp = json.loads(cat_partial.read_bytes())
            self.assertIn("fresh-paint", partial_after_fp["components"])
            self.assertEqual(partial_after_fp["components"]["fresh-paint"]["tag"], "fresh-paint-v0.1.0")


if __name__ == "__main__":
    unittest.main()
