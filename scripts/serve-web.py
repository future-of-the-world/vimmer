#!/usr/bin/env python3
"""Local static-site server with precompressed assets and cache revalidation.

No gameplay service or cross-origin isolation is required. Only the three shipped
assets are exposed; this is a development server, not a production HTTP server.
"""

import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit

ASSETS = {
    "index.html": "text/html; charset=utf-8",
    "vimmer.js": "text/javascript; charset=utf-8",
    "vimmer_bg.wasm": "application/wasm",
}


def encoding_quality(header):
    """Parse coding weights; invalid weights are unacceptable, not server errors."""
    weights = {}
    for item in (header or "").split(","):
        coding, *parameters = item.strip().lower().split(";")
        if not coding:
            continue
        weight = 1.0
        for parameter in parameters:
            key, _, value = parameter.strip().partition("=")
            if key == "q":
                try:
                    weight = float(value)
                except ValueError:
                    weight = 0.0
                if not 0.0 <= weight <= 1.0:
                    weight = 0.0
        weights[coding] = weight
    return weights


class WebHandler(SimpleHTTPRequestHandler):
    def send_head(self):
        name = unquote(urlsplit(self.path).path).removeprefix("/") or "index.html"
        if name not in ASSETS:
            self.send_error(404, "Unknown web asset")
            return None
        source = Path(self.directory) / name
        try:
            source_stat = source.stat()
        except FileNotFoundError:
            self.send_error(404, "Build the web target first")
            return None

        weights = encoding_quality(self.headers.get("Accept-Encoding"))
        identity = weights.get("identity", 0.0 if weights.get("*") == 0 else 1.0)
        choices = [(identity, 0, source, None)]
        for priority, (coding, suffix) in enumerate((("gzip", ".gz"), ("br", ".br")), 1):
            sidecar = source.with_name(name + suffix)
            # Never serve a stale sidecar while a rebuild/compression is in progress.
            if sidecar.is_file() and sidecar.stat().st_mtime_ns >= source_stat.st_mtime_ns:
                choices.append((weights.get(coding, weights.get("*", 0.0)), priority, sidecar, coding))
        weight, _, selected, coding = max(choices, key=lambda item: item[:2])
        if weight == 0.0:
            self.send_error(406, "No acceptable content encoding")
            return None

        stream = selected.open("rb")
        stat = selected.stat()
        etag = f'"{stat.st_mtime_ns:x}-{stat.st_size:x}-{coding or "identity"}"'
        validators = self.headers.get("If-None-Match", "").split(",")
        unchanged = any(value.strip().removeprefix("W/") in (etag, "*") for value in validators)
        self.send_response(304 if unchanged else 200)
        self.send_header("Vary", "Accept-Encoding")
        # Filenames are stable across builds. Revalidate instead of caching stale JS/Wasm.
        self.send_header("Cache-Control", "no-cache")
        self.send_header("ETag", etag)
        if not unchanged:
            self.send_header("Content-Type", ASSETS[name])
            self.send_header("Content-Length", str(stat.st_size))
            if coding:
                self.send_header("Content-Encoding", coding)
        self.end_headers()
        if unchanged:
            stream.close()
            return None
        return stream


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, default=Path("target/web"))
    parser.add_argument("--bind", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8000)
    args = parser.parse_args()
    directory = args.directory.resolve()
    if not all((directory / name).is_file() for name in ASSETS):
        parser.error(f"{directory}: run ./scripts/build-web.sh first")
    handler = partial(WebHandler, directory=str(directory))
    with ThreadingHTTPServer((args.bind, args.port), handler) as server:
        print(f"Vimmer: http://{args.bind}:{server.server_port}/ ({directory})", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
