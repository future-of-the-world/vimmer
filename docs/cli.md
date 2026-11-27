# Vimmer command reference

```text
vimmer [DESKTOP_OPTIONS]
vimmer serve [--bind ADDRESS] [--port PORT]
vimmer convert [INPUT [OUTPUT]] [--fit WIDTHxHEIGHT] [--threshold N]
vimmer vms fmt [INPUT [OUTPUT]]
vimmer vms compile [INPUT [OUTPUT]]
vimmer vma dump [INPUT [OUTPUT]]
vimmer vma decompile [INPUT [OUTPUT]]
```

`-h` and `--help` are equivalent at each level (including `vimmer vma -h`). Help exits without opening a window, starting a server, or consuming stdin. These examples assume `vimmer` is on your `PATH`; see [build and install](build/README.md).

## Files, stdin, and stdout

For `convert`, `vms`, and `vma` commands, the first positional argument is **input** and the second is **output**. An omitted input or `-` reads stdin. An omitted output or `-` writes stdout, except that `vimmer vms fmt drawing.vms` formats a single named file in place. Use `- OUTPUT` to name only the destination. Named outputs replace existing files; if you name both input and output, they cannot be the same file. Errors go to stderr and give a nonzero exit status. Never redirect stdout onto the input file.

```sh
# Named input and output; keep the editable source.
vimmer convert portrait.jpeg portrait.vms
vimmer vms fmt portrait.vms
vimmer vms compile portrait.vms portrait.vma

# Print formatted source without editing the file.
vimmer vms fmt portrait.vms -

# Read JPEG bytes on stdin and write the script on stdout.
vimmer convert < portrait.jpeg > portrait.vms

# Pipe text into the compiler; '-' names stdin, not a file.
printf '%s\n' 'kljh' | vimmer vms compile - square.vma

# Single input path: binary output goes to stdout. Save it with redirection.
vimmer vms compile portrait.vms > portrait.vma

# Read binary stdin, write plain-text stdout.
vimmer vma dump < portrait.vma > strokes.txt

# End-to-end pipeline: no intermediate .vms or .vma file.
vimmer convert portrait.jpeg --fit 90x90 --threshold 139 |
  vimmer vms compile |
  vimmer vma dump - strokes.txt

# Recover an editable drawing from a compiled picture, or copy it for playback on macOS.
vimmer vma decompile portrait.vma portrait.vms
vimmer vma decompile < portrait.vma | pbcopy
```

## `vimmer convert`

Read JPEG or PNG by content, including from a pipe. Output editable UTF-8 Vimmerscript. Flatten transparency onto white, preserve aspect ratio, and scan alternate rows in opposite directions. Horizontal runs are ink; travel between runs is pen-up. Paste on a blank canvas with the cursor near its center. Vimmerscript pen-up cycles mark their endpoints, so the initial cursor position can leave a dot.

| Option | Default | Meaning |
|---|---|---|
| `--fit WIDTHxHEIGHT` | `90x90` | Fit inside a box in **Vimmer cells**, without cropping or stretching. Use positive integers. Each cell spans two samples on each axis. |
| `--threshold N` | `139` | Draw samples strictly darker than `N` (integer 0–255). Increase for more ink. |

The converter rejects input over 64 MiB, a fitted image over four million samples, or a script that would exceed Vimmer’s 1 MiB text limit. For a complex image, reduce `--fit`.

## `vimmer vms`

- **`fmt [INPUT [OUTPUT]]`** normalizes whitespace and indents existing cycles without adding or removing commands. Named paths must end in `.vms`. One named input is formatted in place; add `-` to print the result without changing the file.
- **`compile [INPUT [OUTPUT]]`** executes UTF-8 Vimmerscript from the origin on an empty canvas and writes binary VimmerAssembly. Named paths must end in `.vms` and `.vma` respectively. Invalid syntax is reported with a source location and caret. Writing binary to an interactive terminal is refused; use a file, pipe, or redirection instead. No window is opened.

## `vimmer vma`

- **`decompile [INPUT [OUTPUT]]`** reads binary VMA and writes replayable `.vms`. It recompiles the generated script and compares the geometry before writing output. Reconstruction can fail (for example, a nonempty picture without ink at the origin, or a script exceeding compiler limits). It does not recover the original drawing order, loops, or timing.
- **`dump [INPUT [OUTPUT]]`** reads binary VimmerAssembly and writes one `x1 y1 x2 y2` record per line, in signed half-cell coordinates. A dot has identical endpoints. This is geometry, not a reconstruction of the original commands, repeat counts, or timing.

## `vimmer serve`

Serve the embedded HTML, JavaScript, and WebAssembly bundled at native build time. No directory argument, browser launch, or separate checkout is needed to serve the site. The command prints the bound address and actual port, then runs in the foreground until `Ctrl-C`.

| Option | Default | Meaning |
|---|---|---|
| `--bind ADDRESS` | `127.0.0.1` | IPv4 address. The default is local to this machine; `0.0.0.0` listens on all IPv4 interfaces. |
| `--port PORT` | `8000` | TCP port, 0–65535. Use `0` to choose an available port. |

```sh
vimmer serve                             # http://127.0.0.1:8000/
vimmer serve --bind 0.0.0.0 --port 8080  # LAN: open http://<computer-LAN-IP>:8080/
```

## `vimmer` (desktop)

With no subcommand, launch the app. `--seed N` sets an unsigned 64-bit decimal world seed (built-in default `0x7669_6d6d_6572`); `--mute` starts muted. `--screenshot PATH.png` captures the launch view and exits, or overrides the default screenshot for the Journey or Levels smoke run.

All native screenshot and smoke modes can open windows, including offscreen ink. Use one directory-based capture mode at a time.

| Option | Action |
|---|---|
| `--smoke-test` | Run scripted Journey input; default screenshot `screenshots/smoke.png`. |
| `--smoke-levels` | Batch-solve the pack and return to spawn; default screenshot `screenshots/levels-smoke.png`. |
| `--smoke-hud DIR` | Check HUD resizing and rendering. |
| `--smoke-ink DIR` | Check rendered ink retracing. |
| `--smoke-ink-offscreen DIR` | Repeat the ink check using an offscreen image target. |
| `--smoke-fullmap DIR` | Check full-map behavior. |
| `--smoke-palette DIR` | Check Palette drawing, map, and return. |
| `--smoke-minimap DIR` | Check minimap hide and restore. |
| `--smoke-level-return DIR` | Check Levels and Palette return indicators. |

Diagnostic builds additionally accept `--perf-compact-palette-grid` with the `palette-grid-trial` feature and `--perf-compact-settled-payload` with the native `settled-payload-trial` feature. Default builds do not expose these options.
