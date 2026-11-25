# Deploying Vimmer on Caddy

Vimmer is a static site. Caddy can serve it directly; the host does not need Python, Rust, Node, or a game backend. `bin/serve-web.py` is only for local development and browser diagnostics.

## Build and publish

Build on a development or CI machine from the repository root:

```sh
rustup target add wasm32-unknown-unknown
./bin/build-web.sh
```

Install the exact `wasm-bindgen-cli` version printed by the build script if it is missing or mismatched. Use the default build for deployment, without diagnostic features.

Copy `index.html`, `vimmer.js`, and `vimmer_bg.wasm` from `target/web/` into a dedicated directory on the Caddy host, such as `/srv/vimmer`. Keep them together and make them readable by the Caddy service. Copy the corresponding `.gz` and `.br` sidecars if present; they are optional and must come from the same build. Do not publish the repository or the rest of `target/`. When updating, publish the whole build together (for example, switch a release-directory symlink) so requests do not pick up a mix of old and new files during the copy.

## Caddyfile

```caddyfile
vimmer.example.com {
    root * /srv/vimmer
    header Cache-Control "no-cache"
    file_server {
        precompressed br gzip
    }
}
```

Replace `vimmer.example.com` with your hostname and point its DNS at the server. For a public site using Caddy's automatic HTTPS, ensure the usual HTTP/HTTPS ports (80 and 443) are reachable. `no-cache` allows browsers to store the files but requires revalidation because their names stay the same across releases. Caddy's file server serves `.wasm` as `application/wasm` and falls back to the uncompressed files when no suitable sidecar exists. No cross-origin isolation headers or reverse proxy are required.

After validating and reloading Caddy, open the site in a WebGL2-capable browser. To check the Wasm response and optional compression:

```sh
curl -I https://vimmer.example.com/vimmer_bg.wasm
curl -I -H 'Accept-Encoding: br, gzip' https://vimmer.example.com/vimmer_bg.wasm
```
