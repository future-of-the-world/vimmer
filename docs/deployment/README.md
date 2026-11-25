# Deploy the browser build

Vimmer is a static site. The host does not need a Rust, Node, or Python runtime, a game backend, a reverse proxy, or cross-origin isolation headers. `bin/serve-web.py` is for local development.

## Publish the files

1. Run the default [browser build](../build/README.md#browser) on a development or CI machine.
2. Copy `index.html`, `vimmer.js`, and `vimmer_bg.wasm` from `target/web/` to a dedicated web root. Copy their `.gz` and `.br` files too if available and your server can serve precompressed assets. Keep all files from the same build.
3. Serve the site over HTTPS and ensure the Wasm response uses `Content-Type: application/wasm`. Because filenames stay the same across releases, configure browsers to revalidate rather than treating the files as immutable.

## Caddy example

Put the files in `/srv/vimmer` and make the directory and files accessible to Caddy:

```caddyfile
vimmer.example.com {
    root * /srv/vimmer
    header Cache-Control "no-cache"
    file_server {
        precompressed br gzip
    }
}
```

Replace the example hostname and point its DNS at your server. For public automatic HTTPS, ensure Caddy can use the appropriate ports and certificate challenge for your setup. Validate and reload the configuration, then open the site in a WebGL2 browser. You can also check the Wasm response:

```sh
curl -I https://vimmer.example.com/vimmer_bg.wasm
curl -I -H 'Accept-Encoding: br, gzip' https://vimmer.example.com/vimmer_bg.wasm
```

The second request should show a `Content-Encoding` when a matching sidecar is present. Without a sidecar, Caddy serves the uncompressed file.
