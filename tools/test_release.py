"""Exercise release metadata and packaging without publishing or using a signing key."""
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

    def test_package(self):
        with tempfile.TemporaryDirectory() as work:
            folder = Path(work)
            (folder / "core").mkdir()
            for name in ("core/Cargo.toml", "core/Cargo.lock", "components.json"):
                shutil.copyfile(ROOT / name, folder / name)
            version = "1.2.3-rc.4"
            subprocess.run([sys.executable, ROOT / "tools/set_release_version.py", version],
                           cwd=folder, check=True)
            for name in ("core/Cargo.toml", "core/Cargo.lock"):
                self.assertIn(f'version = "{version}"', (folder / name).read_text())
            dist = folder / "dist"
            dist.mkdir()
            spec = json.loads((folder / "components.json").read_bytes())
            files = [c["artifact"] for c in spec["components"].values()]
            files += ["install.sh", "uninstall.sh", "status.sh", "cornice-passtrue-pc.zip"]
            for name in files:
                (dist / name).write_bytes(name.encode())

            def generate(tag):
                return subprocess.run(
                    [sys.executable, ROOT / "tools/generate_manifest.py",
                     "--repo", "kekkodance/cornice", "--tag", tag],
                    cwd=folder, capture_output=True, text=True,
                )

            self.assertNotEqual(generate("v0.0.1").returncode, 0)
            result = generate("v" + version)
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = json.loads((dist / "manifest.json").read_bytes())
            self.assertEqual(manifest["components"]["core"]["version"], version)
            sums = (dist / "SHA256SUMS.txt").read_text().splitlines()
            self.assertEqual(sums[0], f"# cornice kekkodance/cornice v{version}")
            self.assertCountEqual([line[66:] for line in sums[1:]], ["manifest.json", *files])
            (dist / "status.sh").unlink()
            self.assertIn("Missing release artifact", generate("v" + version).stderr)

    def test_module_only_release(self):
        with tempfile.TemporaryDirectory() as work:
            folder = Path(work)
            (folder / "core").mkdir()
            for name in ("core/Cargo.toml", "core/Cargo.lock", "components.json"):
                shutil.copyfile(ROOT / name, folder / name)
            orig_spec = json.loads((folder / "components.json").read_bytes())
            orig_core = orig_spec["components"]["core"]["version"]
            release_version = "9.8.7"
            subprocess.run(
                [sys.executable, ROOT / "tools/set_release_version.py",
                 "--keep-core-version", release_version],
                cwd=folder, check=True,
            )
            for name in ("core/Cargo.toml", "core/Cargo.lock"):
                self.assertIn(f'version = "{orig_core}"', (folder / name).read_text())
                self.assertNotIn(f'version = "{release_version}"', (folder / name).read_text())
            spec = json.loads((folder / "components.json").read_bytes())
            self.assertEqual(spec["cornice_version"], release_version)
            self.assertEqual(spec["components"]["core"]["version"], orig_core)

            dist = folder / "dist"
            dist.mkdir()
            files = [c["artifact"] for c in spec["components"].values()]
            files += ["install.sh", "uninstall.sh", "status.sh", "cornice-passtrue-pc.zip"]
            for name in files:
                (dist / name).write_bytes(name.encode())

            result = subprocess.run(
                [sys.executable, ROOT / "tools/generate_manifest.py",
                 "--repo", "kekkodance/cornice", "--tag", "v" + release_version],
                cwd=folder, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = json.loads((dist / "manifest.json").read_bytes())
            self.assertEqual(manifest["tag"], "v" + release_version)
            self.assertEqual(manifest["components"]["core"]["version"], orig_core)

            # Mismatched Cargo.toml vs components.json must fail --keep-core-version
            spec["components"]["core"]["version"] = "0.0.1"
            (folder / "components.json").write_bytes((json.dumps(spec, indent=2) + "\n").encode())
            mismatch = subprocess.run(
                [sys.executable, ROOT / "tools/set_release_version.py",
                 "--keep-core-version", release_version],
                cwd=folder, capture_output=True, text=True,
            )
            self.assertNotEqual(mismatch.returncode, 0)
            self.assertIn("does not match", mismatch.stderr)


if __name__ == "__main__":
    unittest.main()
