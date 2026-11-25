# Browser development tools

The shipped page is `web/index.html`. The build copies it into `target/web/` alongside the generated JS and Wasm. The Node package here is for development only.

## Routine checks

From the repository root:

```sh
./bin/check
npm --prefix tools/browser ci
npm --prefix tools/browser test
```

`bin/check` runs the Rust checks. The Node suite tests browser helpers and the HTML bootstrap without launching real browsers. It needs Node 20+ and Python 3 for the local WebDriver fixture test.

For browser regressions, build and serve the game:

```sh
./bin/build-web.sh
python3 bin/serve-web.py
```

For hosting on Caddy instead of using the local development server, see [web deployment](../../docs/web-deployment.md).

In another terminal, run the checks against the running server:

```sh
npm --prefix tools/browser run check -- chrome
npm --prefix tools/browser run check:pen -- chrome
```

Chrome must be installed locally for those commands. To run with Playwright Firefox or WebKit, install the corresponding browsers with `npm --prefix tools/browser exec -- playwright install firefox webkit` and pass `firefox` or `webkit` instead. Installed Safari requires Remote Automation and a local `safaridriver` on port 4445; checks supporting `firefox-stock` use a local `geckodriver` on port 4446 by default.

## Layout

- `checks/`: the general browser regression and the production pen-input regression.
- `lib/`: shared drivers, command fixtures, probes, and validation helpers.
- `tests/`: Node tests for the shipped HTML and the browser tooling.
- `experiments/`: opt-in rendering comparisons, performance capture, and offline analysis. Run these directly from the repository root with `node tools/browser/experiments/<name>.mjs`. They are not part of the routine check commands.

Experiments may need two separately served builds, Rust diagnostic features, or captured reports. In particular, the Journey pilot needs a specific hash-pinned historical build and fixtures under `target/perf-journey/`; those inputs are not in Git, and the current game does not expose a player entry to Journey. Its validator tests still run as part of the Node suite.

Keep generated reports, screenshots, and temporary fixtures in ignored directories such as `target/`.
