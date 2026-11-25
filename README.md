# Vimmer

Vimmer is a quiet, keyboard-first 2D playground for drawing with Vim-style movement. Move **Vimmy** around a grid, leave an ink trail, or lift the pen and travel without drawing. The same Rust and Bevy game runs in a native window or in a WebGL2 browser.

## Play

You start in the hub. Walk right into **Levels** to solve authored maps in order: land on the goal within the move limit, or the level restarts. Walk down into **Palette** for an open canvas with no move limit. Hold Esc to return from either mode. Journey remains in the code for internal use, but it has no playable entrance in the current hub.

| Keys | Action |
| --- | --- |
| `h j k l` | Move left, down, up, or right. Combine perpendicular directions to move diagonally. |
| `a s d`, `f` | Add 1, 3, or 5 to the movement counter; subtract half a cell with `f`. |
| `;` | Lift or lower the pen. |
| `g`, `u`, `p`, `c` | Start or stop recording with `g`; stopping plays the recording as one counted move. Open or close a repeat cycle with `u` or `p`; interrupt with `c`. |
| Cmd/Ctrl+C, Cmd/Ctrl+V | Copy the last move as command text, or paste and execute command text. For example, `(kl)` is one diagonal move. |
| `i`, `o` | Enlarge or shrink the minimap. At maximum size, hold `i` to open the full map in Levels or Palette; hold `o` to return. In the full map, `-` and `=` zoom, arrows pan, and backslash toggles Follow and Inspect. |
| `r`, `m`, Tab | Select the animation mode for the next operation, toggle sound, or hide/show the control overlays. |
| Hold Backspace/Delete | Clear the drawing in Palette. |

## Run locally

From the repository root, with Rust 1.95 or newer:

```sh
cargo run --locked
```

To run in a browser, follow the [web build instructions](docs/build/README.md#browser), then open the URL printed by the local server.

## How the code is organized

- [`src/main.rs`](src/main.rs) assembles the Bevy app and runs input, gameplay, audio, and rendering systems.
- [`src/game.rs`](src/game.rs), [`src/level.rs`](src/level.rs), and [`src/world.rs`](src/world.rs) manage the hub and mode transitions, validate the level JSON, and define grid terrain.
- [`src/motion.rs`](src/motion.rs), [`src/command.rs`](src/command.rs), and [`src/buffer.rs`](src/buffer.rs) handle movement, recording and replay, and clipboard commands. Physical controls and pasted commands feed the same movement logic.
- [`src/ink.rs`](src/ink.rs), [`src/minimap.rs`](src/minimap.rs), [`src/fullmap.rs`](src/fullmap.rs), and [`src/map_view.rs`](src/map_view.rs) handle ink drawing and map views. [`assets/`](assets/) holds the authored levels, font, and Vimmy artwork.
- [`web/index.html`](web/index.html) starts the game in the browser. [`bin/`](bin/) contains build and check commands; [`tools/browser/`](tools/browser/) contains browser checks and development diagnostics.

## Documentation

- [Build and run](docs/build/README.md)
- [Deploy on a static web server](docs/deployment/README.md)
- [Desktop and browser targets](docs/targets/README.md)
