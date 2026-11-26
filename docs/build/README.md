# Build and run Vimmer

Run these commands from the repository root. Vimmer uses Rust 1.95 or newer and Bevy 0.19.1. Keep `Cargo.lock` in use so local builds match the project dependency versions.

## Desktop

The native CLI embeds the gzipped browser assets. On a fresh checkout, install the [browser build prerequisites](#browser) and build those assets first. Repeat the web build before packaging after web/game changes. Set `VIMMER_WEB_DIR` at native build time to use an alternate prebuilt asset directory. No environment variable or asset directory is needed at runtime for `serve`.

```sh
./bin/build-web.sh
cargo run --locked
cargo build --release --locked
```

The release binary is written to `target/release/` by default. Desktop builds read the levels from the checkout at runtime; see [targets](../targets/README.md#desktop) before moving the executable elsewhere.

See the [CLI reference](../cli.md) or print the native controls and command-line options:

```sh
cargo run --locked -- --help
```

## Browser

Install the Wasm target and the `wasm-bindgen` CLI version pinned in `Cargo.lock` (currently `0.2.130`). The build script also requires Bash and Python 3. Install the `brotli` CLI if you want Brotli assets as well as gzip.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
./bin/build-web.sh
python3 bin/serve-web.py
```

Open <http://127.0.0.1:8000/>. The build script checks the CLI version and prints the required version if it has changed. Output goes to `target/web/` unless `CARGO_TARGET_DIR` is set. If it is set, use the server command printed by the script so it serves the correct directory.

Use the default build for [deployment](../deployment/README.md); options such as `--features perf` are for diagnostics.

## Development checks

Prefer these checks for routine validation: they don't open windows or take desktop focus.

```sh
./bin/check
python3 -m unittest discover -s bin -p 'test_web_*.py'
npm --prefix tools/browser ci
npm --prefix tools/browser test
```

The Rust check needs `rustfmt` and Clippy. The browser tooling needs Node 20+ and npm.

### Live browser checks (headless by default)

With the web build served locally, use the headless checks for live regressions. Both default to installed Chrome, Playwright Firefox, and Playwright WebKit. Install the Playwright browsers once after `npm ci`, or pass `-- chrome` to either check if you only need Chrome.

```sh
./tools/browser/node_modules/.bin/playwright install firefox webkit
npm --prefix tools/browser run check
npm --prefix tools/browser run check:pen
```

### Checks that need a visible window

Only opt into a visible window when the test requires it. Playwright WebKit is not real Safari, and Playwright Firefox is not stock Firefox. Vimmer's WebDriver adapters for Safari and stock Firefox require a visible window, a configured driver, and an explicit `VIMMER_HEADLESS=0`:

```sh
VIMMER_HEADLESS=0 npm --prefix tools/browser run check -- safari
# Use firefox-stock instead for stock Firefox.
```

Foreground benchmarks and native screenshot and `--smoke-*` runs can also take focus. Even `--smoke-ink-offscreen` creates a native window; it only changes the render target. Ask before launching a check that can take focus, or run it in a separate graphical session or on a dedicated test machine.
