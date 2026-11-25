"""Run with: python3 -m unittest discover -s scripts -p 'test_web_*.py'."""

import gzip
from http.client import HTTPConnection
import importlib.util
import os
from pathlib import Path
import tempfile
from threading import Thread
import unittest

spec = importlib.util.spec_from_file_location("serve_web", Path(__file__).with_name("serve-web.py"))
web = importlib.util.module_from_spec(spec)
spec.loader.exec_module(web)


class QuietHandler(web.WebHandler):
    def log_message(self, *_):
        pass


class WebServerTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        self.data = b"test web asset " * 100
        for name in web.ASSETS:
            source = self.root / name
            source.write_bytes(self.data)
            (self.root / (name + ".gz")).write_bytes(gzip.compress(self.data))
            # Opaque Brotli fixture tests selection, not a second decompressor.
            (self.root / (name + ".br")).write_bytes(b"brotli fixture")
        self.server = web.ThreadingHTTPServer(
            ("127.0.0.1", 0),
            lambda *args, **kwargs: QuietHandler(*args, directory=str(self.root), **kwargs),
        )
        self.thread = Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()
        self.directory.cleanup()

    def request(self, path="/vimmer_bg.wasm", method="GET", **headers):
        connection = HTTPConnection(*self.server.server_address)
        connection.request(method, path, headers=headers)
        response = connection.getresponse()
        status, result_headers, body = response.status, dict(response.getheaders()), response.read()
        connection.close()
        return status, result_headers, body

    def test_gzip_round_trip_and_wasm_mime(self):
        status, headers, body = self.request(**{"Accept-Encoding": "gzip"})
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "application/wasm")
        self.assertEqual(headers["Content-Encoding"], "gzip")
        self.assertEqual(headers["Vary"], "Accept-Encoding")
        self.assertEqual(headers["Cache-Control"], "no-cache")
        self.assertEqual(int(headers["Content-Length"]), len(body))
        self.assertEqual(gzip.decompress(body), self.data)

    def test_brotli_preferred_on_ties_and_head_matches_get(self):
        status, headers, body = self.request(**{"Accept-Encoding": "gzip, br"})
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Encoding"], "br")
        self.assertEqual(body, b"brotli fixture")
        status, head, body = self.request(method="HEAD", **{"Accept-Encoding": "gzip, br"})
        self.assertEqual(status, 200)
        self.assertEqual(head["Content-Length"], headers["Content-Length"])
        self.assertEqual(head["ETag"], headers["ETag"])
        self.assertEqual(body, b"")

    def test_weights_disabled_codings_and_identity_fallback(self):
        status, headers, body = self.request(
            **{"Accept-Encoding": "br;q=0, gzip;q=.8, identity;q=.1"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Encoding"], "gzip")
        self.assertEqual(gzip.decompress(body), self.data)
        for value in ["br;q=0, gzip;q=0", "unknown", "gzip;q=NaN", "br;q=broken", ""]:
            with self.subTest(value=value):
                status, headers, body = self.request(**{"Accept-Encoding": value})
                self.assertEqual(status, 200)
                self.assertNotIn("Content-Encoding", headers)
                self.assertEqual(body, self.data)
        self.assertEqual(self.request(**{"Accept-Encoding": "*;q=0"})[0], 406)

    def test_revalidation_is_encoding_specific(self):
        _, headers, _ = self.request(**{"Accept-Encoding": "gzip"})
        status, unchanged, body = self.request(
            **{"Accept-Encoding": "gzip", "If-None-Match": headers["ETag"]}
        )
        self.assertEqual(status, 304)
        self.assertEqual(body, b"")
        self.assertEqual(unchanged["Vary"], "Accept-Encoding")
        self.assertEqual(unchanged["Cache-Control"], "no-cache")
        status, _, body = self.request(**{"If-None-Match": headers["ETag"]})
        self.assertEqual(status, 200)
        self.assertEqual(body, self.data)

    def test_stale_sidecars_and_new_builds_do_not_reuse_old_content(self):
        _, old_headers, _ = self.request()
        source = self.root / "vimmer_bg.wasm"
        source.write_bytes(b"new build")
        future = max(path.stat().st_mtime_ns for path in self.root.iterdir()) + 1_000_000_000
        os.utime(source, ns=(future, future))
        status, headers, body = self.request(
            **{"Accept-Encoding": "br, gzip", "If-None-Match": old_headers["ETag"]}
        )
        self.assertEqual(status, 200)
        self.assertNotIn("Content-Encoding", headers)
        self.assertNotEqual(headers["ETag"], old_headers["ETag"])
        self.assertEqual(body, b"new build")

    def test_only_shipped_files_are_exposed(self):
        for path in ["/../Cargo.toml", "/%2e%2e/Cargo.toml", "/.git/config", "/vimmer_bg.wasm.gz"]:
            with self.subTest(path=path):
                self.assertEqual(self.request(path=path)[0], 404)
        for path, content_type in [("/", "text/html"), ("/index.html?v=2", "text/html"),
                                   ("/vimmer.js", "text/javascript")]:
            status, headers, _ = self.request(path=path)
            self.assertEqual(status, 200)
            self.assertTrue(headers["Content-Type"].startswith(content_type))


if __name__ == "__main__":
    unittest.main()
