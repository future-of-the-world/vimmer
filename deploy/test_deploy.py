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
WALLET = "tonconnect-manifest.json"
TON = "vimmers/ton-live.mjs"
CANVAS = "vimmer.js"
POINTER = "pointer-focus.mjs"
HANDOFF = "drawing-handoff.mjs"
DIALOG = "drawing-dialog.css"
DIALOG_JS = "drawing-dialog.mjs"
TYPOGRAPHY = "typography.css"
REGULAR = "assets/fonts/FiraMono-Regular.ttf"
TON_URL = f"/_immutable/{'b' * 32}/{TON}"
GALLERY_HTML = f'<body data-mode="live" data-ton-module="{TON_URL}">gallery home</body>'
CANVAS_URL = f"/_immutable/{'c' * 32}/{CANVAS}"
POINTER_URL = f"/_immutable/{'d' * 32}/{POINTER}"
HANDOFF_URL = f"/_immutable/{'e' * 32}/{HANDOFF}"
DIALOG_URL = f"/_immutable/{'f' * 32}/{DIALOG}"
DIALOG_JS_URL = f"/_immutable/{'1' * 32}/{DIALOG_JS}"
TYPOGRAPHY_URL = f"/_immutable/{'2' * 32}/{TYPOGRAPHY}"
REGULAR_URL = f"/_immutable/{'3' * 32}/{REGULAR}"
ORIGIN = "https://staging.example.com"


class DeployTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.build = self.root / "build"
        self.stage = self.root / "stage"
        self.upload = self.root / "upload"
        for name in ("index.html", "canvas/index.html", "tour/index.html", "vimmers/index.html"):
            self.write(name, "site")
        self.write("404.html", (DEPLOY.parents[1] / "web/404.html").read_text())
        self.write("index.html", "desktop home")
        self.write("webp/vimmy.webp", "vimmy")
        self.write("vimmers/index.html", GALLERY_HTML)
        self.write("vimmers/status.html", "network status")
        self.write("asset-manifest.json", json.dumps({
            ICON: ICON_URL, TON: TON_URL, CANVAS: CANVAS_URL, POINTER: POINTER_URL,
            HANDOFF: HANDOFF_URL, DIALOG: DIALOG_URL, DIALOG_JS: DIALOG_JS_URL,
            TYPOGRAPHY: TYPOGRAPHY_URL, REGULAR: REGULAR_URL,
        }))
        self.write(TYPOGRAPHY_URL[1:], f'@font-face {{ src: url("{REGULAR_URL}") }}')
        self.write(REGULAR_URL[1:], "bundled font")
        self.write(POINTER_URL[1:], "shared pointer focus")
        self.write(HANDOFF_URL[1:], "shared drawing handoff")
        self.write(DIALOG_URL[1:], "shared drawing dialog style")
        self.write(DIALOG_JS_URL[1:], "shared drawing dialog behavior")
        self.write(TON_URL[1:], "wallet bundle")
        self.write(CANVAS_URL[1:], "canvas bundle")
        self.write(WALLET, json.dumps({"name": "Vimmers", "url": "https://vimmer.lol"}))
        self.write("collection/index.html", "retired page")
        self.write("collection/tonconnect-manifest.json", "{}")
        self.write(ICON_URL[1:], "icon")
        self.write(ICON_URL[1:] + ".gz", "sidecar")
        self.write(f"_immutable/{'b' * 32}/{ICON}", "stale")
        self.write("index.html.br", "sidecar")
        # Capture the Wrangler invocation without installing anything or reaching Cloudflare.
        stub = self.root / "npx"
        stub.write_text('#!/bin/sh\nset -eu\nif [ -f worker.mjs ] && grep -q worker.mjs wrangler.json; then cp wrangler.json "$UPLOAD.art"; fi\ncp wrangler.json "$UPLOAD.json"\nprintf "%s\\n" "$@" > "$UPLOAD"\n')
        stub.chmod(0o755)
        verifier = self.root / "node"
        verifier.write_text('#!/bin/sh\nset -eu\n'
                            'if [ "$(basename "$1")" = build-preview.mjs ]; then touch "$3/worker.mjs"; '
                            'if grep -qx core "$2"; then touch "$3/discovery.mjs"; fi; exit 0; fi\n'
                            'test "$(basename "$1")" = testnet-deploy-verify.mjs\n'
                            'printf "%s" "$2" > "$UPLOAD.check"\ngrep -Eqx "wallet bundle|core" "$2"\n')
        verifier.chmod(0o755)

    def write(self, name, text):
        file = self.build / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def deploy(self, *args, origin=None, site="vimmers"):
        env = {**os.environ, "PATH": f"{self.root}:{os.environ['PATH']}", "UPLOAD": str(self.upload)}
        env.pop("SITE_ORIGIN", None)
        target = ["--origin", origin] if origin else []
        return subprocess.run(
            [sys.executable, DEPLOY, "--site", site, "--build-dir", self.build, *target, *args],
            env=env, capture_output=True, text=True,
        )

    def test_missing_page_uses_the_selected_domain_and_its_own_root(self):
        for site, origin, domain in (("vimmer", None, "vimmer.dev"), ("vimmers", None, "vimmers.dev"),
                                     ("vimmer", ORIGIN, ORIGIN.removeprefix("https://"))):
            with self.subTest(site=site, domain=domain):
                stage = self.root / domain
                result = self.deploy("--dry-run", "--stage-dir", stage, site=site, origin=origin)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(f'<a href="/">{domain} →</a>', (stage / "404.html").read_text())

    def test_default_origin_is_the_vimmers_apex(self):
        result = self.deploy("--dry-run", "--stage-dir", self.stage, origin=None)
        self.assertEqual(result.returncode, 0, result.stderr)
        manifest = json.loads((self.stage / WALLET).read_text())
        self.assertEqual(manifest["url"], "https://vimmers.dev")
        self.assertEqual(manifest["iconUrl"], "https://vimmers.dev" + ICON_URL)

    def test_desktop_does_not_ship_the_gallery_or_wallet(self):
        result = self.deploy("--dry-run", "--stage-dir", self.stage, site="vimmer", origin=None)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.stage / "index.html").read_text(), "desktop home")
        self.assertTrue((self.stage / "canvas/index.html").exists())
        self.assertFalse((self.stage / "vimmers").exists())
        self.assertFalse((self.stage / WALLET).exists())
        self.assertFalse((self.stage / "status.html").exists())
        self.assertFalse((self.stage / "webp/vimmy.webp").exists())
        self.assertFalse((self.stage / TON_URL[1:]).exists())
        self.assertEqual(json.loads((self.stage / "asset-manifest.json").read_text()), {
            ICON: ICON_URL, CANVAS: CANVAS_URL, POINTER: POINTER_URL,
            HANDOFF: HANDOFF_URL, DIALOG: DIALOG_URL, DIALOG_JS: DIALOG_JS_URL,
            TYPOGRAPHY: TYPOGRAPHY_URL, REGULAR: REGULAR_URL,
        })
        self.assertTrue((self.stage / POINTER_URL[1:]).is_file())

    def test_dry_run_stages_only_current_files_and_rewrites_wallet_origin(self):
        result = self.deploy("--dry-run", "--stage-dir", self.stage, origin=ORIGIN)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.upload.exists())
        self.assertFalse((self.stage / "collection").exists())
        self.assertEqual(json.loads((self.stage / WALLET).read_text()), {
            "name": "Vimmers", "url": ORIGIN, "iconUrl": ORIGIN + ICON_URL,
        })
        self.assertEqual(json.loads((self.build / WALLET).read_text())["url"], "https://vimmer.lol")
        self.assertEqual((self.stage / ICON_URL[1:]).read_text(), "icon")
        self.assertEqual((self.stage / "index.html").read_text(), GALLERY_HTML)
        self.assertEqual((self.stage / "status.html").read_text(), "network status")
        self.assertEqual((self.stage / "webp/vimmy.webp").read_text(), "vimmy")
        self.assertFalse((self.stage / "vimmers").exists())
        self.assertFalse((self.stage / "canvas").exists())
        self.assertEqual(json.loads((self.stage / "asset-manifest.json").read_text()), {
            ICON: ICON_URL, TON: TON_URL, POINTER: POINTER_URL, HANDOFF: HANDOFF_URL,
            DIALOG: DIALOG_URL, DIALOG_JS: DIALOG_JS_URL,
            TYPOGRAPHY: TYPOGRAPHY_URL, REGULAR: REGULAR_URL,
        })
        self.assertTrue((self.stage / POINTER_URL[1:]).is_file())
        self.assertTrue((self.stage / HANDOFF_URL[1:]).is_file())
        self.assertTrue((self.stage / DIALOG_URL[1:]).is_file())
        self.assertTrue((self.stage / DIALOG_JS_URL[1:]).is_file())
        self.assertTrue((self.stage / TYPOGRAPHY_URL[1:]).is_file())
        self.assertTrue((self.stage / REGULAR_URL[1:]).is_file())
        self.assertEqual(len([f for f in self.stage.rglob("*") if f.is_file()]), 15)
        self.assertIn("Access-Control-Allow-Origin: *", (self.stage / "_headers").read_text())

    def test_discovery_is_bound_only_to_the_core_gallery(self):
        db = "12345678-1234-1234-1234-123456789012"
        self.assertNotEqual(self.deploy("--discovery-db", db, site="vimmer").returncode, 0)
        self.assertNotEqual(self.deploy("--discovery-db", db).returncode, 0)
        self.write(TON_URL[1:], "core")
        self.assertNotEqual(self.deploy("--discovery-db", "invalid").returncode, 0)
        self.assertNotEqual(self.deploy().returncode, 0)
        self.assertFalse(self.upload.exists())
        history = "abcdef01-1234-1234-1234-123456789012"
        self.assertNotEqual(self.deploy("--discovery-db", db).returncode, 0)
        self.assertNotEqual(self.deploy("--monitoring-db", history).returncode, 0)
        self.assertNotEqual(self.deploy("--discovery-db", db, "--monitoring-db", "invalid").returncode, 0)
        self.assertNotEqual(self.deploy("--discovery-db", history, "--monitoring-db", history.upper()).returncode, 0)
        self.assertFalse(self.upload.exists())
        result = self.deploy("--discovery-db", db, "--monitoring-db", history)
        self.assertEqual(result.returncode, 0, result.stderr)
        site = json.loads(self.upload.with_suffix(".json").read_text())
        self.assertEqual(site["main"], "discovery.mjs")
        self.assertEqual(site["d1_databases"], [{"binding": "DB", "database_id": db},
                                                {"binding": "MONITOR", "database_id": history}])
        self.assertEqual(site["triggers"]["crons"], ["* * * * *", "*/15 * * * *"])
        self.assertEqual(site["ratelimits"][0]["simple"], {"limit": 30, "period": 60})
        self.assertEqual(site["assets"]["run_worker_first"], ["/api/search", "/api/status"])
        self.assertNotIn("d1_databases", json.loads(self.upload.with_suffix(".art").read_text()))

    def test_upload_separates_art_from_static_sites(self):
        for site in ("vimmer", "vimmers"):
            stage = self.stage / site
            result = self.deploy("--stage-dir", stage, site=site)
            self.assertEqual(result.returncode, 0, result.stderr)
            check = self.upload.with_suffix(".check")
            if site == "vimmers":
                self.assertEqual(Path(check.read_text()), (stage / TON_URL[1:]).resolve())
            else:
                self.assertFalse(check.exists())
            args = self.upload.read_text().splitlines()
            self.assertEqual(args[0], "--yes")
            self.assertTrue(args[1].startswith("wrangler@"))
            self.assertEqual(args[2:], ["deploy", "--config", "wrangler.json"])
            config = json.loads(self.upload.with_suffix(".json").read_text())
            self.assertEqual(config["name"], site + "-dev")
            self.assertNotIn("main", config)
            art_config = self.upload.with_suffix(".art")
            if site == "vimmers":
                art = json.loads(art_config.read_text())
                self.assertEqual(art["name"], "vimmers-preview-dev")
                self.assertEqual(art["main"], "worker.mjs")
                self.assertNotIn("assets", art)
                self.assertEqual(art["routes"], [{"pattern": "preview.vimmers.dev", "custom_domain": True}])
            else:
                self.assertFalse(art_config.exists())
            self.assertFalse(config["workers_dev"])
            self.assertFalse(config["preview_urls"])
            self.assertEqual(config["routes"], [{"pattern": site + ".dev", "custom_domain": True}])
            self.assertEqual(config["assets"]["directory"], str(stage.resolve()))
            self.assertEqual(config["assets"]["not_found_handling"], "404-page")
            self.assertFalse((stage / "wrangler.json").exists())
            self.assertIn(f"X-Vimmer-Site: {site}-dev", (stage / "_headers").read_text())

    def test_failed_collection_check_prevents_upload(self):
        self.write(TON_URL[1:], "unverified")
        result = self.deploy()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("collection verification", result.stderr)
        self.assertFalse(self.upload.exists())

    def test_cannot_upload_to_a_different_origin(self):
        result = self.deploy(origin="https://vimmers.lol")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.upload.exists())

    def test_gallery_refuses_upload_without_a_live_ton_build(self):
        self.write("vimmers/index.html", '<body data-mode="preview" data-ton-module="">gallery home</body>')
        result = self.deploy()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("require a configured TON build", result.stderr)
        self.assertFalse(self.upload.exists())

    def mobile_canvas_release(self):
        manifest = self.build / "asset-manifest.json"
        assets = json.loads(manifest.read_text())
        gestures = f"/_immutable/{'4' * 32}/canvas-gestures.mjs"
        wasm = f"/_immutable/{'5' * 32}/vimmer_bg.wasm"
        assets.update({"canvas-gestures.mjs": gestures, "vimmer_bg.wasm": wasm})
        manifest.write_text(json.dumps(assets))
        self.write(gestures[1:], "gesture handler")
        self.write(wasm[1:], "canvas WebAssembly")
        self.write("canvas/index.html",
                   f'<canvas data-module="{CANVAS_URL}"></canvas><script>import "{gestures}";</script>')
        return wasm

    def test_canvas_gestures_reject_stale_glue_before_upload(self):
        self.mobile_canvas_release()
        result = self.deploy(site="vimmer")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing the set_mobile_canvas_view export", result.stderr)
        self.assertFalse(self.upload.exists())

    def test_canvas_speed_button_rejects_glue_without_playback_exports(self):
        wasm = self.mobile_canvas_release()
        canvas = self.build / "canvas/index.html"
        canvas.write_text(canvas.read_text() + '<button id="canvas-speed"></button>')
        glue = "export function set_mobile_canvas_view() {}\n"
        self.write(CANVAS_URL[1:], glue + f"new URL('{wasm}', import.meta.url);")
        result = self.deploy("--dry-run", site="vimmer")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing the observe_mobile_playback_speed export", result.stderr)

    def test_fullmap_button_requires_the_mobile_map_exports(self):
        wasm = self.mobile_canvas_release()
        canvas = self.build / "canvas/index.html"
        canvas.write_text(canvas.read_text() + '<button id="canvas-map"></button>')
        glue = "export function set_mobile_canvas_view() {}\n"
        self.write(CANVAS_URL[1:], glue + f"new URL('{wasm}', import.meta.url);")
        result = self.deploy("--dry-run", site="vimmer")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing the observe_mobile_fullmap export", result.stderr)

    def test_canvas_gestures_stage_only_with_matching_wasm(self):
        wasm = self.mobile_canvas_release()
        glue = "export function set_mobile_canvas_view(x, y, zoom) {}\n"
        self.write(CANVAS_URL[1:], glue + f"new URL('/wrong{wasm}', import.meta.url);")
        mismatch = self.deploy("--dry-run", site="vimmer")
        self.assertIn("mismatched vimmer.js and WebAssembly", mismatch.stderr)
        self.write(CANVAS_URL[1:], glue + f"new URL('{wasm}', import.meta.url);")
        match = self.deploy("--dry-run", "--stage-dir", self.stage, site="vimmer")
        self.assertEqual(match.returncode, 0, match.stderr)
        self.assertTrue((self.stage / wasm[1:]).is_file())

    def test_rejects_invalid_asset_urls_without_uploading(self):
        self.write("asset-manifest.json", json.dumps({ICON: "/_immutable/../private.png"}))
        result = self.deploy("--stage-dir", self.stage)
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
