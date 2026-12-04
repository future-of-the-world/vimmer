import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

DEPLOY = Path(__file__).resolve().parents[1] / "bin/deploy"
ICON = "assets/vimmy-wallet.png"
ICON_URL = f"/_immutable/{'a' * 32}/{ICON}"
WALLET = "vimmers/tonconnect-manifest.json"
ORIGIN = "https://staging.example.com"


class DeployTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.build = self.root / "build"
        self.stage = self.root / "stage"
        self.upload = self.root / "upload"
        for name in ("index.html", "404.html", "canvas/index.html", "tour/index.html", "vimmers/index.html"):
            self.write(name, "site")
        self.write("asset-manifest.json", json.dumps({ICON: ICON_URL}))
        self.write(WALLET, json.dumps({"name": "Vimmer", "url": "https://vimmer.lol"}))
        self.write("collection/index.html", "retired page")
        self.write("collection/tonconnect-manifest.json", "{}")
        self.write(ICON_URL[1:], "icon")
        self.write(ICON_URL[1:] + ".gz", "sidecar")
        self.write(f"_immutable/{'b' * 32}/{ICON}", "stale")
        self.write("index.html.br", "sidecar")
        # Capture the Wrangler invocation without installing anything or reaching Cloudflare.
        stub = self.root / "npx"
        stub.write_text('#!/bin/sh\nset -eu\ntest -f vimmers/tonconnect-manifest.json\nprintf "%s\\n" "$@" > "$UPLOAD"\n')
        stub.chmod(0o755)

    def write(self, name, text):
        file = self.build / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def deploy(self, *args, origin=ORIGIN):
        env = {**os.environ, "PATH": f"{self.root}:{os.environ['PATH']}", "UPLOAD": str(self.upload)}
        env.pop("SITE_ORIGIN", None)
        target = ["--origin", origin] if origin else []
        return subprocess.run(
            [sys.executable, DEPLOY, "--build-dir", self.build, *target, *args],
            env=env, capture_output=True, text=True,
        )

    def test_default_origin_is_the_vimmer_apex(self):
        result = self.deploy("--dry-run", "--stage-dir", self.stage, origin=None)
        self.assertEqual(result.returncode, 0, result.stderr)
        manifest = json.loads((self.stage / WALLET).read_text())
        self.assertEqual(manifest["url"], "https://vimmer.dev")
        self.assertEqual(manifest["iconUrl"], "https://vimmer.dev" + ICON_URL)

    def test_dry_run_stages_only_current_files_and_rewrites_wallet_origin(self):
        result = self.deploy("--dry-run", "--stage-dir", self.stage)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.upload.exists())
        self.assertFalse((self.stage / "collection").exists())
        self.assertEqual(json.loads((self.stage / WALLET).read_text()), {
            "name": "Vimmer", "url": ORIGIN, "iconUrl": ORIGIN + ICON_URL,
        })
        self.assertEqual(json.loads((self.build / WALLET).read_text())["url"], "https://vimmer.lol")
        self.assertEqual((self.stage / ICON_URL[1:]).read_text(), "icon")
        self.assertEqual(len([f for f in self.stage.rglob("*") if f.is_file()]), 9)
        self.assertIn("Access-Control-Allow-Origin: *", (self.stage / "_headers").read_text())

    def test_upload_calls_wrangler_in_the_staged_release(self):
        result = self.deploy("--project", "vimmer-wallet", "--branch", "wallet-test")
        self.assertEqual(result.returncode, 0, result.stderr)
        args = self.upload.read_text().splitlines()
        self.assertEqual(args[0], "--yes")
        self.assertTrue(args[1].startswith("wrangler@"))
        self.assertEqual(args[2:], ["pages", "deploy", ".", "--project-name=vimmer-wallet", "--branch=wallet-test"])

    def test_rejects_invalid_asset_urls_without_uploading(self):
        self.write("asset-manifest.json", json.dumps({ICON: "/_immutable/../private.png"}))
        result = self.deploy("--project", "vimmer-wallet", "--branch", "wallet-test", "--stage-dir", self.stage)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("invalid asset URL", result.stderr)
        self.assertFalse(self.stage.exists())
        self.assertFalse(self.upload.exists())

    def test_rejects_oversized_files(self):
        with (self.build / ICON_URL[1:]).open("r+b") as file:
            file.truncate(25 * 1024 * 1024 + 1)
        result = self.deploy("--dry-run")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("25 MiB", result.stderr)
        self.assertFalse(self.upload.exists())


if __name__ == "__main__":
    unittest.main()
