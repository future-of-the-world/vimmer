# Build and run Vimmer

Run these commands from the repository root. Vimmer uses Rust 1.95 or newer and Bevy 0.19.1. Keep `Cargo.lock` in use so local builds match the project dependency versions.

## Desktop

Install the [one-time Wasm prerequisites](#browser), then use one Cargo build for both editions. `cargo build` produces the desktop executable, publishes a matching static site in `target/web/`, and embeds the same web assets in the executable. `vimmer serve` needs no checkout or asset directory.

```sh
cargo build --locked           # target/debug/vimmer and target/web/
cargo build --release --locked # target/release/vimmer and target/web/
```

To use the CLI as `vimmer` from any directory, install the executable in a directory on your `PATH`. For example:

```sh
mkdir -p "$HOME/.local/bin"
install -m 755 target/debug/vimmer "$HOME/.local/bin/vimmer"
export PATH="$HOME/.local/bin:$PATH"  # If this directory is not already on your PATH.
vimmer --help
```

Use `target/release/vimmer` instead if you built with `--release`. The data commands and `vimmer serve` only need the executable. Desktop mode still reads levels from the checkout used to build it, so keep that checkout available. See [desktop targets](../targets/README.md#desktop) and the [CLI reference](../cli.md).

## Browser

Install the Wasm target and the `wasm-bindgen` CLI version pinned in `Cargo.lock` (currently `0.2.130`). Neither Bash nor Python is required for the build. Install the optional `brotli` CLI before building if you want `.br` files for static hosting; gzip is always produced.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
```

After [building and installing `vimmer`](#desktop), start the local server:

```sh
vimmer serve
```

Open <http://127.0.0.1:8000/>. A native Cargo build compiles the Wasm edition using the `wasm-release` profile and the same package features. The nested build has its own `target/web-cargo/` cache and does not recursively build the desktop edition. If you change the target directory, the cache and `web/` move with it. With unchanged inputs Cargo skips this work.

Use the default build for [deployment](../deployment/README.md); options such as `--features perf` are for diagnostics.

## Development checks

Prefer these checks for routine validation: they don't open windows or take desktop focus.

```sh
./bin/check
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
