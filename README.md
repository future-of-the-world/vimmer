# Vimmer

**Vimmerscript** is a language for describing a movable picture in a single line of text. The line describes how a pen moves and where it leaves ink. The language is still being refined before its first release.

**Vimmer** is the visual interpreter for Vimmerscript. Paste a line into Vimmer and watch it draw the picture. The interface shows each control and serves as its own guide, so you can discover it as you go.

## Run locally

[Build and install `vimmer`](docs/build/README.md) on your `PATH`, then run:

```sh
vimmer        # Launch the desktop app.
vimmer serve  # Serve the web app at http://127.0.0.1:8000/.
```

## Documentation

- [CLI reference, including stdin/stdout pipelines](docs/cli.md)
- [Vimmerscript (`.vms`) and compiling to VimmerAssembly (`.vma`)](docs/vimmerscript/README.md#source-and-compiled-files)
- [Build and run](docs/build/README.md)
- [Deploy on a static web server](docs/deployment/README.md)
- [Desktop and browser targets](docs/targets/README.md)
