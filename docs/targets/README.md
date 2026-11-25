# Application targets

The same Rust gameplay and level validation code runs on desktop and in the browser. The targets differ in how the game starts, how the levels are loaded, and how it is distributed.

| | Desktop | Browser |
| --- | --- | --- |
| Build target | Native host target | `wasm32-unknown-unknown` |
| Entry point | Native `main()` opens a Bevy window | `web/index.html` loads the Wasm module asynchronously and calls the exported `start()` |
| Level data | Reads `assets/levels/*.json` at runtime | `build.rs` bundles the same JSON files at build time |
| Runtime | A desktop graphics environment compatible with Bevy | A WebGL2-capable browser served over HTTP locally or HTTPS when deployed |
| Output | Native `vimmer` executable | Static HTML, JavaScript, and Wasm, with optional precompressed files |

## Desktop

The native build enables Bevy's multithreaded runtime and X11 support, and adds a macOS-specific input plugin on macOS. The repository does not define installers or a supported-OS matrix. Run from the checkout: the current level loader resolves `assets/levels/` relative to the checkout path used at compile time, so the binary alone is not a portable distribution. Native command-line options include `--mute`, `--reduced-motion`, and `--no-motion`.

## Browser

The web build enables Bevy's WebGL2 backend. The HTML shell manages canvas focus, browser input defaults, and gesture-based audio recovery. Native command-line options do not apply. Level edits require a rebuild to update the web catalog; the browser does not load separate level JSON files from the server.

See [build instructions](../build/README.md) and [web deployment](../deployment/README.md).
