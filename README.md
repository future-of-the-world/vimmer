# Vimmer

**Vimmerscript** is a language for describing a movable picture in a single line of text. The line describes how a pen moves and where it leaves ink. The language is still being refined before its first release.

**Vimmer** is the visual interpreter for Vimmerscript. Paste a line into Vimmer and watch it draw the picture. The interface shows each control and serves as its own guide, so you can discover it as you go.

## Run locally

From the repository root, with Rust 1.95 or newer:

```sh
cargo run --locked
```

For the browser version, follow the [web build instructions](docs/build/README.md#browser).

## Documentation

- [Vimmerscript (`.vms`) and compiling to VimmerAssembly (`.vma`)](docs/vimmerscript/README.md#source-and-compiled-files)
- [Build and run](docs/build/README.md)
- [Deploy on a static web server](docs/deployment/README.md)
- [Desktop and browser targets](docs/targets/README.md)
