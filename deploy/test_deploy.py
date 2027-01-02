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
TON = "gallery/ton-live.mjs"
CANVAS = "vimmer.js"
POINTER = "pointer-focus.mjs"
HANDOFF = "drawing-handoff.mjs"
DIALOG = "drawing-dialog.css"
DIALOG_JS = "drawing-dialog.mjs"
TYPOGRAPHY = "typography.css"
REGULAR = "assets/fonts/FiraMono-Regular.ttf"
LICENSE = "LICENSE.txt"
LICENSE_TEXT = "MIT License\n"
TON_URL = f"/_immutable/{'b' * 32}/{TON}"
GALLERY_HTML = f'<body data-mode="live" data-ton-module="{TON_URL}"><a href="/">Vimmer</a> / Gallery</body>'
COLLECTION = "0:" + "ab" * 32
DESKTOP_HTML = '<a href="/gallery">Gallery</a> desktop home'


def ton_bundle(network="testnet", collection=COLLECTION, body="wallet bundle"):
    # Mirror the header ton/build/build-vimmers.mjs writes, followed by a body the stub verifier accepts.
    return f'const VIMMER_TON_CONFIG = {json.dumps({"network": network, "vimmersAddress": collection})};\n{body}\n'
CANVAS_URL = f"/_immutable/{'c' * 32}/{CANVAS}"
POINTER_URL = f"/_immutable/{'d' * 32}/{POINTER}"
HANDOFF_URL = f"/_immutable/{'e' * 32}/{HANDOFF}"
DIALOG_URL = f"/_immutable/{'f' * 32}/{DIALOG}"
DIALOG_JS_URL = f"/_immutable/{'1' * 32}/{DIALOG_JS}"
TYPOGRAPHY_URL = f"/_immutable/{'2' * 32}/{TYPOGRAPHY}"
REGULAR_URL = f"/_immutable/{'3' * 32}/{REGULAR}"
LICENSE_URL = f"/_immutable/{'6' * 32}/{LICENSE}"
ORIGIN = "https://staging.example.com"


class DeployTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.build = self.root / "build"
        self.stage = self.root / "stage"
        self.upload = self.root / "upload"
        for name in ("index.html", "canvas/index.html", "tour/index.html", "gallery/index.html",
                     "privacy/index.html", "terms/index.html", "license/index.html"):
            self.write(name, "site")
        self.write("404.html", (DEPLOY.parents[1] / "web/404.html").read_text())
        self.write("index.html", DESKTOP_HTML)
        self.write("webp/vimmy.webp", "vimmy")
        self.write("gallery/index.html", GALLERY_HTML)
        self.write("gallery/status.html", "network status")
        self.write("asset-manifest.json", json.dumps({
            ICON: ICON_URL, TON: TON_URL, CANVAS: CANVAS_URL, POINTER: POINTER_URL,
            HANDOFF: HANDOFF_URL, DIALOG: DIALOG_URL, DIALOG_JS: DIALOG_JS_URL,
            TYPOGRAPHY: TYPOGRAPHY_URL, REGULAR: REGULAR_URL, LICENSE: LICENSE_URL,
        }))
        self.write(TYPOGRAPHY_URL[1:], f'@font-face {{ src: url("{REGULAR_URL}") }}')
        self.write(REGULAR_URL[1:], "bundled font")
        self.write(LICENSE_URL[1:], LICENSE_TEXT)
        self.write(POINTER_URL[1:], "shared pointer focus")
        self.write(HANDOFF_URL[1:], "shared drawing handoff")
        self.write(DIALOG_URL[1:], "shared drawing dialog style")
        self.write(DIALOG_JS_URL[1:], "shared drawing dialog behavior")
        self.write(TON_URL[1:], ton_bundle())
        self.write(CANVAS_URL[1:], "canvas bundle")
        self.write(WALLET, json.dumps({"name": "Vimmer", "url": "https://vimmer.dev"}))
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
        wake = self.root / "curl"
        wake.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$UPLOAD.wake"\n')
        wake.chmod(0o755)
        verifier = self.root / "node"
        verifier.write_text('#!/bin/sh\nset -eu\n'
                            'if [ "$(basename "$1")" = build-preview.mjs ]; then touch "$3/worker.mjs"; '
                            'if grep -qx registry "$2"; then touch "$3/discovery.mjs"; fi; exit 0; fi\n'
                            'test "$(basename "$1")" = testnet-deploy-verify.mjs\n'
                            'printf "%s" "$2" > "$UPLOAD.check"\ngrep -Eqx "wallet bundle|registry" "$2"\n')
        verifier.chmod(0o755)

    def write(self, name, text):
        file = self.build / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def deploy(self, *args, origin=None, environment="testnet", origins=None):
        env = {**os.environ, "PATH": f"{self.root}:{os.environ['PATH']}", "UPLOAD": str(self.upload)}
        env.pop("SITE_ORIGIN", None)
        if origins:
            env["VIMMER_ORIGINS"] = str(origins)
        target = ["--origin", origin] if origin else []
        return subprocess.run(
            [sys.executable, DEPLOY, "--environment", environment, "--build-dir", self.build, *target, *args],
            env=env, capture_output=True, text=True,
        )

    def test_missing_page_uses_the_canonical_domain_or_dry_run_override(self):
        for origin, domain in ((None, "vimmer.dev"), (ORIGIN, ORIGIN.removeprefix("https://"))):
            with self.subTest(domain=domain):
                stage = self.root / domain
                result = self.deploy("--dry-run", "--stage-dir", stage, origin=origin)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(f'<a href="/">{domain} →</a>', (stage / "404.html").read_text())

    def test_single_site_includes_canvas_gallery_and_wallet(self):
        result = self.deploy("--dry-run", "--stage-dir", self.stage)
        self.assertEqual(result.returncode, 0, result.stderr)
        manifest = json.loads((self.stage / WALLET).read_text())
        self.assertEqual(manifest["url"], "https://vimmer.dev")
        self.assertEqual(manifest["iconUrl"], "https://vimmer.dev" + ICON_URL)
        self.assertEqual((self.stage / "index.html").read_text(), DESKTOP_HTML)
        self.assertEqual((self.stage / "gallery/index.html").read_text(), GALLERY_HTML)
        for page in ("canvas", "tour", "privacy", "terms", "license"):
            self.assertTrue((self.stage / page / "index.html").exists())
        self.assertTrue((self.stage / TON_URL[1:]).exists())
        self.assertTrue((self.stage / CANVAS_URL[1:]).exists())

    def test_dry_run_stages_only_current_files_and_rewrites_wallet_origin(self):
        result = self.deploy("--dry-run", "--stage-dir", self.stage, origin=ORIGIN)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.upload.exists())
        self.assertFalse((self.stage / "collection").exists())
        self.assertEqual(json.loads((self.stage / WALLET).read_text()), {
            "name": "Vimmer", "url": ORIGIN, "iconUrl": ORIGIN + ICON_URL,
        })
        self.assertEqual(json.loads((self.build / WALLET).read_text())["url"], "https://vimmer.dev")
        self.assertEqual((self.stage / ICON_URL[1:]).read_text(), "icon")
        self.assertEqual((self.stage / "gallery/index.html").read_text(), GALLERY_HTML)
        self.assertEqual((self.stage / "status.html").read_text(), "network status")
        self.assertEqual((self.stage / "webp/vimmy.webp").read_text(), "vimmy")
        self.assertFalse((self.stage / "vimmers").exists())
        self.assertEqual(json.loads((self.stage / "asset-manifest.json").read_text()), {
            ICON: ICON_URL, TON: TON_URL, CANVAS: CANVAS_URL, POINTER: POINTER_URL, HANDOFF: HANDOFF_URL,
            DIALOG: DIALOG_URL, DIALOG_JS: DIALOG_JS_URL,
            TYPOGRAPHY: TYPOGRAPHY_URL, REGULAR: REGULAR_URL, LICENSE: LICENSE_URL,
        })
        self.assertTrue((self.stage / POINTER_URL[1:]).is_file())
        self.assertTrue((self.stage / HANDOFF_URL[1:]).is_file())
        self.assertTrue((self.stage / DIALOG_URL[1:]).is_file())
        self.assertTrue((self.stage / DIALOG_JS_URL[1:]).is_file())
        self.assertTrue((self.stage / TYPOGRAPHY_URL[1:]).is_file())
        self.assertTrue((self.stage / REGULAR_URL[1:]).is_file())
        self.assertEqual((self.stage / LICENSE_URL[1:]).read_text(), LICENSE_TEXT)
        self.assertEqual(len([f for f in self.stage.rglob("*") if f.is_file()]), 23)
        self.assertIn("Access-Control-Allow-Origin: *", (self.stage / "_headers").read_text())

    def test_default_testnet_build_replaces_preview_and_binds_both_databases(self):
        # Exercise the actual no-flags path without touching the checkout's target/web.
        script = self.root / "bin/deploy"
        script.parent.mkdir()
        script.write_bytes(DEPLOY.read_bytes())
        config = self.root / "deploy"
        config.mkdir()
        for name in ("origins.json", "testnet.json"):
            (config / name).write_bytes((DEPLOY.parents[1] / "deploy" / name).read_bytes())
        release = json.loads((config / "testnet.json").read_text())
        bundle = {"network": "testnet", "vimmersAddress": release["collection"],
                  "collectionCodeHash": release["collectionCodeHash"], "controllerCodeHash": "registry"}
        self.write(TON_URL[1:], f'const VIMMER_TON_CONFIG = {json.dumps(bundle)};\nregistry\n')
        output = self.root / "target/web"
        output.mkdir(parents=True)
        (output / "index.html").write_text("preview")
        cargo = self.root / "cargo"
        cargo.write_text("""#!/bin/sh
set -eu
test "$VIMMER_TON_NETWORK" = testnet
test -z "${VIMMER_TON_RPC:-}"
echo "$VIMMER_TON_VIMMERS_ADDRESS $VIMMER_TON_COLLECTION_CODE_HASH" > inputs
cp -R build/. target/web/
""")
        cargo.chmod(0o755)
        env = dict(os.environ, PATH=f"{self.root}:{os.environ['PATH']}", UPLOAD=str(self.upload),
                   VIMMER_TON_NETWORK="mainnet", VIMMER_TON_RPC="https://wrong.example")
        env.pop("WEB_BUILD", None)
        env.pop("VIMMER_ORIGINS", None)
        command = [sys.executable, script, "--environment", "testnet"]
        result = subprocess.run(command, env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "inputs").read_text().split(),
                         [release["collection"], release["collectionCodeHash"]])
        site = json.loads(self.upload.with_suffix(".json").read_text())
        self.assertEqual([db["database_id"] for db in site["d1_databases"]],
                         [release["discoveryDb"], release["monitoringDb"]])
        self.upload.unlink()
        cargo.write_text("#!/bin/sh\nexit 1\n")
        result = subprocess.run(command, env=env, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("testnet build", result.stderr)
        self.assertFalse(self.upload.exists())

    def test_discovery_is_bound_only_to_the_registry_gallery(self):
        db = "12345678-1234-1234-1234-123456789012"
        self.assertNotEqual(self.deploy("--discovery-db", db).returncode, 0)
        self.write(TON_URL[1:], ton_bundle(body="registry"))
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
        self.assertEqual(site["compatibility_flags"], ["fetch_redirect_error"])
        self.assertEqual(site["d1_databases"], [{"binding": "DB", "database_id": db},
                                                {"binding": "MONITOR", "database_id": history}])
        self.assertEqual(site["triggers"]["crons"], [])
        wake = self.upload.with_suffix(".wake").read_text().splitlines()
        self.assertEqual(wake[-2:], ['{"operation":"wake"}', "https://vimmer.dev/api/mint"])
        self.assertEqual(site["durable_objects"]["bindings"], [{"name": "COLLECTION_SYNC", "class_name": "CollectionSync"}])
        self.assertEqual(site["migrations"][0]["new_sqlite_classes"], ["CollectionSync"])
        self.assertEqual([limit["name"] for limit in site["ratelimits"]], ["SEARCH_LIMIT", "DRAWING_LIMIT"])
        self.assertTrue(all(limit["simple"] == {"limit": 30, "period": 60} for limit in site["ratelimits"]))
        self.assertEqual(site["assets"]["run_worker_first"], ["/api/*"])
        self.assertEqual([b["binding"] for b in site["r2_buckets"]], ["DRAWINGS", "EVENTS"])
        self.assertNotEqual(site["r2_buckets"][0]["bucket_name"], site["r2_buckets"][1]["bucket_name"])
        producers = site["queues"]["producers"]
        self.assertEqual([q["binding"] for q in producers], ["PAYMENTS", "PUBLICATION"])
        self.assertEqual({q["queue"] for q in producers}, {q["queue"] for q in site["queues"]["consumers"]})
        self.assertEqual(len({q["queue"] for q in producers}), 2)
        self.assertFalse(self.upload.with_suffix(".art").exists())

    def test_upload_routes_preview_subdomain_and_verifies_unified_site(self):
        result = self.deploy("--stage-dir", self.stage)
        self.assertEqual(result.returncode, 0, result.stderr)
        check = self.upload.with_suffix(".check")
        self.assertEqual(Path(check.read_text()), (self.stage / TON_URL[1:]).resolve())
        args = self.upload.read_text().splitlines()
        self.assertEqual(args[0], "--yes")
        self.assertTrue(args[1].startswith("wrangler@"))
        self.assertEqual(args[2:], ["deploy", "--config", "wrangler.json"])
        config = json.loads(self.upload.with_suffix(".json").read_text())
        self.assertEqual(config["name"], "vimmer-testnet")
        self.assertNotIn("main", config)
        art = json.loads(self.upload.with_suffix(".art").read_text())
        self.assertEqual(art["name"], "vimmer-preview-testnet")
        self.assertEqual(art["main"], "worker.mjs")
        self.assertNotIn("assets", art)
        self.assertNotIn("d1_databases", art)
        self.assertEqual(art["routes"], [{"pattern": "preview.vimmer.dev", "custom_domain": True}])
        self.assertFalse(config["workers_dev"])
        self.assertFalse(config["preview_urls"])
        self.assertEqual(config["routes"], [{"pattern": "vimmer.dev", "custom_domain": True}])
        self.assertEqual(config["assets"]["directory"], str(self.stage.resolve()))
        self.assertEqual(config["assets"]["not_found_handling"], "404-page")
        self.assertFalse((self.stage / "wrangler.json").exists())
        self.assertIn("X-Vimmer-Site: vimmer-testnet", (self.stage / "_headers").read_text())

    def test_failed_collection_check_prevents_upload(self):
        self.write(TON_URL[1:], ton_bundle(body="unverified"))
        result = self.deploy()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("collection verification", result.stderr)
        self.assertFalse(self.upload.exists())

    def test_cannot_upload_to_a_different_origin(self):
        result = self.deploy(origin="https://vimmer.fun")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.upload.exists())

    def test_gallery_refuses_upload_without_a_live_ton_build(self):
        self.write("gallery/index.html", '<body data-mode="preview" data-ton-module=""><a href="/">Vimmer</a> / Gallery</body>')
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
        result = self.deploy()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing the set_mobile_canvas_view export", result.stderr)
        self.assertFalse(self.upload.exists())

    def test_canvas_speed_button_rejects_glue_without_playback_exports(self):
        wasm = self.mobile_canvas_release()
        canvas = self.build / "canvas/index.html"
        canvas.write_text(canvas.read_text() + '<button id="canvas-speed"></button>')
        glue = "export function set_mobile_canvas_view() {}\n"
        self.write(CANVAS_URL[1:], glue + f"new URL('{wasm}', import.meta.url);")
        result = self.deploy("--dry-run")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing the observe_mobile_playback_speed export", result.stderr)

    def test_fullmap_button_requires_the_mobile_map_exports(self):
        wasm = self.mobile_canvas_release()
        canvas = self.build / "canvas/index.html"
        canvas.write_text(canvas.read_text() + '<button id="canvas-map"></button>')
        glue = "export function set_mobile_canvas_view() {}\n"
        self.write(CANVAS_URL[1:], glue + f"new URL('{wasm}', import.meta.url);")
        result = self.deploy("--dry-run")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing the observe_mobile_fullmap export", result.stderr)

    def test_canvas_gestures_stage_only_with_matching_wasm(self):
        wasm = self.mobile_canvas_release()
        glue = "export function set_mobile_canvas_view(x, y, zoom) {}\n"
        self.write(CANVAS_URL[1:], glue + f"new URL('/wrong{wasm}', import.meta.url);")
        mismatch = self.deploy("--dry-run")
        self.assertIn("mismatched vimmer.js and WebAssembly", mismatch.stderr)
        self.write(CANVAS_URL[1:], glue + f"new URL('{wasm}', import.meta.url);")
        match = self.deploy("--dry-run", "--stage-dir", self.stage)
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

    def test_gallery_must_be_built_for_the_environment(self):
        other = "0:" + "cd" * 32
        origins = self.root / "origins.json"
        origins.write_text(json.dumps({"testnet": {"vimmer": "https://vimmer.dev", "preview": "https://preview.vimmer.dev",
                                                   "collection": COLLECTION}}))
        self.write(TON_URL[1:], ton_bundle(network="mainnet"))
        result = self.deploy(origins=origins)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("targets the mainnet network", result.stderr)
        self.write(TON_URL[1:], ton_bundle(collection=other))
        result = self.deploy(origins=origins)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("is not the pinned collection", result.stderr)
        origins.write_text(json.dumps({"testnet": {"vimmer": "https://vimmer.dev", "preview": "https://preview.vimmer.dev",
                                                   "collection": "EQabc"}}))
        result = self.deploy(origins=origins)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must be a raw", result.stderr)
        self.assertFalse(self.upload.exists())

    def test_mainnet_publishes_only_the_pinned_collection(self):
        origins = self.root / "origins.json"
        origins.write_text(json.dumps({"mainnet": {"vimmer": "https://vimmer.fun", "preview": "https://preview.vimmer.fun",
                                                   "collection": COLLECTION}}))
        self.write(WALLET, json.dumps({"name": "Vimmer", "url": "https://vimmer.fun"}))
        self.write(TON_URL[1:], ton_bundle(network="mainnet", collection="0:" + "cd" * 32))
        result = self.deploy(environment="mainnet", origins=origins)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("is not the pinned collection", result.stderr)
        self.assertFalse(self.upload.exists())
        self.write(TON_URL[1:], ton_bundle(network="mainnet"))
        result = self.deploy(environment="mainnet", origins=origins)
        self.assertEqual(result.returncode, 0, result.stderr)
        config = json.loads(self.upload.with_suffix(".json").read_text())
        self.assertEqual(config["name"], "vimmer-mainnet")
        self.assertEqual(config["routes"], [{"pattern": "vimmer.fun", "custom_domain": True}])
        art = json.loads(self.upload.with_suffix(".art").read_text())
        self.assertEqual(art["name"], "vimmer-preview-mainnet")
        self.assertEqual(art["routes"], [{"pattern": "preview.vimmer.fun", "custom_domain": True}])

    def test_mainnet_requires_the_unpinned_default_origins_to_stay_unused(self):
        self.write(TON_URL[1:], ton_bundle(network="mainnet"))
        self.write(WALLET, json.dumps({"name": "Vimmer", "url": "https://vimmer.fun"}))
        result = self.deploy(environment="mainnet")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Pin the mainnet collection", result.stderr)
        self.assertFalse(self.upload.exists())

    def test_refuses_pages_built_for_another_environment(self):
        self.write(WALLET, json.dumps({"name": "Vimmer", "url": "https://vimmer.fun"}))
        result = self.deploy("--dry-run")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must identify Vimmer at https://vimmer.dev", result.stderr)
        self.write(WALLET, json.dumps({"name": "Vimmer", "url": "https://vimmer.dev"}))
        self.write("index.html", '<a href="https://other.example/">Gallery</a> desktop home')
        result = self.deploy("--dry-run")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not link to /gallery", result.stderr)


if __name__ == "__main__":
    unittest.main()
