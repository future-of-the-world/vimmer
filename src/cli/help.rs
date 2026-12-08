use super::{Command, Op, Result, is_help};
use std::ffi::OsString;

pub(super) fn show_topic(args: &[OsString]) -> Result<()> {
    if args.is_empty() || matches!(args, [arg] if is_help(arg)) {
        Command::Root.print_help();
        return Ok(());
    }
    match args {
        [arg] if arg == "controls" => {
            println!("{CONTROLS}");
            return Ok(());
        }
        [arg] if arg == "smoke" => {
            print_smoke();
            return Ok(());
        }
        _ => {}
    }

    let mut cmd = Command::Root;
    for arg in args {
        cmd = cmd.child(arg).ok_or_else(|| {
            cmd.usage_error(format_args!(
                "unknown help topic: {}",
                arg.to_string_lossy()
            ))
        })?;
    }
    cmd.print_help();
    Ok(())
}

impl Command {
    pub(super) fn print_help(self) {
        let page = match self {
            Self::Root => ROOT,
            Self::Vms => VMS,
            Self::Vma => VMA,
            Self::Serve => SERVE,
            Self::Data(Op::Convert) => CONVERT,
            Self::Data(Op::Compile) => {
                println!(
                    "{COMPILE_START}{} moves.\n\n{COMPILE_EXAMPLES}",
                    vimmer_script::DEFAULT_COMPILE_MOVES
                );
                return;
            }
            Self::Data(Op::Format) => FMT,
            Self::Data(Op::Decompile) => DECOMPILE,
            Self::Data(Op::Dump) => DUMP,
        };
        println!("{page}");
    }
}

const ROOT: &str = "Vimmer — a keyboard-driven drawing app and Vimmerscript toolkit

Usage:
  vimmer [DESKTOP OPTIONS]
  vimmer <COMMAND> [ARGS]

Commands:
  serve      Serve the web app without opening a browser
  convert    Convert still images to Vimmerscript, or Vimmerscript to GIF
  vms        Compile or format Vimmerscript (.vms)
  vma        Decompile or inspect compiled drawings (.vma)

Desktop options:
  --seed <N>               Use a reproducible world seed
  --mute                   Start with sound muted
  --screenshot <PATH.png>  Capture desktop startup and exit

Help:
  -h, --help               Show this help
  help <COMMAND> [SUBCOMMAND]
                           Show command help (also available with --help)
  help controls            Show desktop keyboard controls
  help smoke               Show developer smoke-test options

Examples:
  vimmer                            Launch the desktop app
  vimmer convert photo.png art.vms  Convert an image to Vimmerscript
  vimmer help vms compile           Show help for compiling a drawing";

const VMS: &str = "Work with editable Vimmerscript (.vms).

Usage:
  vimmer vms <COMMAND> [ARGS]

Commands:
  compile  Compile Vimmerscript to a binary drawing (.vma)
  fmt      Format Vimmerscript (a single named input is changed in place)

Run `vimmer vms <COMMAND> --help` for command details.";

const VMA: &str = "Work with compiled drawings (.vma).

Usage:
  vimmer vma <COMMAND> [ARGS]

Commands:
  decompile  Convert a compiled drawing to editable Vimmerscript
  dump       Print stroke endpoints as text

Run `vimmer vma <COMMAND> --help` for command details.";

const SERVE: &str = "Serve the embedded web app until Ctrl-C, without opening a browser.
No asset directory is needed.

Usage:
  vimmer serve [OPTIONS]

Options:
  --bind <ADDRESS>  IPv4 address to listen on [default: 127.0.0.1]
  --port <PORT>     TCP port, 0–65535; 0 picks a free port [default: 8000]
  -h, --help        Show this help

Examples:
  vimmer serve              Serve at http://127.0.0.1:8000/
  vimmer serve --port 8080  Use port 8080 instead";

const CONVERT: &str = "Convert between images and Vimmerscript.
Still images become centered, editable Vimmerscript. A named .gif output
animates Vimmerscript in execution order.

Usage:
  vimmer convert [OPTIONS] [INPUT [OUTPUT]]

Arguments:
  INPUT   SVG, JPEG, still PNG, BMP, or Netpbm (PBM, PGM, PPM, PAM).
          Images are detected by content. JPEG EXIF orientation is applied,
          and transparency is flattened onto white.
          For GIF output, use a .vms input file. Both modes accept - for stdin.
  OUTPUT  Vimmerscript (omit or use - for stdout), or a named .gif file.
          Replaces a named file.

SVG is rendered as static vector artwork. Use outlined text and embedded paths;
image references are ignored; patterns, filters, masks, and <use> are unsupported.

GIFs frame the drawing on muted grid paper (up to 512 pixels on the longest
side). Vimmy plays the script at normal movement speed, speeding up only if
needed to fit the loop. The finished drawing holds without Vimmy for at least
one fifth of the loop.
Scripts that exceed 100,000 executed moves are rejected.

Image-to-Vimmerscript options:
  --fit <WIDTHxHEIGHT>  Fit inside this box in Vimmer cells without stretching.
                        Use positive dimensions; two image samples per cell
                        on each axis [default: 180x180 cells = 360x360 samples].
  --threshold <N>       Draw samples darker than N [0–255; default: 139]
GIF option:
  --duration <SECONDS>  Duration of one loop [1–30 whole seconds; default: 5]

  -h, --help            Show this help

Examples:
  vimmer convert artwork.svg art.vms --fit 128x128
  vimmer convert art.vms art.gif
  vimmer convert - art.gif --duration 8 < art.vms
  vimmer convert < artwork.svg > art.vms
  vimmer convert photo.jpeg | vimmer vms compile - art.vma";

const COMPILE_START: &str = "Compile UTF-8 Vimmerscript to a binary drawing (.vma).

Usage:
  vimmer vms compile [OPTIONS] [INPUT [OUTPUT]]

Arguments:
  INPUT   .vms source file (omit or use - for stdin)
  OUTPUT  .vma file (omit or use - for stdout). Replaces a named file.
          Binary output must go to a file or pipe, not a terminal.

Options:
  -h, --help       Show this help
  --max-moves <N>  Reject drawings that execute more than N moves.
                   Default: ";

const COMPILE_EXAMPLES: &str = r"Examples:
  vimmer vms compile art.vms art.vma
  printf 'kljh\n' | vimmer vms compile - square.vma";

const FMT: &str = "Format Vimmerscript without changing what it draws.

Usage:
  vimmer vms fmt [INPUT [OUTPUT]]

Arguments:
  INPUT   .vms source file (omit or use - for stdin)
          A single named input is modified in place.
  OUTPUT  .vms file (replaced if it exists). Use - to print to stdout
          without changing INPUT. With stdin, omitted OUTPUT means stdout.

Options:
  -h, --help  Show this help

Examples:
  vimmer vms fmt art.vms    Format the file in place
  vimmer vms fmt art.vms -  Print the formatted script without modifying it";

const DECOMPILE: &str = "Convert a compiled drawing to editable Vimmerscript.
Recompiling the result reproduces the drawing's geometry.

Usage:
  vimmer vma decompile [INPUT [OUTPUT]]

Arguments:
  INPUT   Binary VMA drawing (omit or use - for stdin)
  OUTPUT  Vimmerscript (omit or use - for stdout). Replaces a named file.

Options:
  -h, --help  Show this help

Examples:
  vimmer vma decompile art.vma art.vms";

const DUMP: &str = "Print stroke endpoints, not the original script.
Each line contains x1 y1 x2 y2 in signed half-cell units.

Usage:
  vimmer vma dump [INPUT [OUTPUT]]

Arguments:
  INPUT   Binary VMA drawing (omit or use - for stdin)
  OUTPUT  Stroke list (omit or use - for stdout). Replaces a named file.

Options:
  -h, --help  Show this help

Examples:
  vimmer vma dump art.vma strokes.txt
  vimmer vma dump < art.vma";

const CONTROLS: &str = r"Desktop keyboard controls

Drawing:
  h j k l      Move left / down / up / right
  a s d        Add +1 / +3 / +5 to the counter
  f            Subtract half from the counter (minimum 0.5)
  '            Reverse ink for the next move or cycle
  g            Open a cycle; a counter or ' before g opens a nested cycle
               Unprefixed g closes; closing the outer cycle plays it
  c            Interrupt movement, playback, or recording
  Cmd/Ctrl+C   Copy the last movement as command text
  Cmd/Ctrl+V   Execute clipboard command text or draw a copied still image
  Backspace/Delete (hold for one second)
               Stop drawing and clear Canvas ink (Backspace is Mac Delete)
               The next move skips its departure dot, not its destination dot

Display and audio:
  Tab          Hide or restore control overlays (keep the minimap)
  m            Mute or unmute
  + / -        Enlarge or shrink the minimap; + restores a hidden panel
  Hold -       At minimum size, hide the minimap (hold for one second)
  Hold +       At maximum size, open the full map
  Esc          Return from full map to minimap
  Full map:    - / + zoom, arrow keys pan, \ toggles follow / free pan

Direction tiles and sound/Tab labels are clickable.
Hold shortcuts are keyboard-only.";

fn print_smoke() {
    println!(
        "Developer smoke tests

Usage:
  vimmer <SMOKE OPTION>

These checks can open a native window, including the offscreen ink check.

Options:
  --smoke-test                  Run scripted Journey input and capture it
  --smoke-levels                Solve the Levels pack and return to spawn
  --smoke-hud <DIR>             Check HUD rendering across resizes
  --smoke-ink <DIR>             Check rendered K/J ink retracing
  --smoke-ink-offscreen <DIR>   Check the same poses in an offscreen target
  --smoke-fullmap <DIR>         Check full-map shortcuts
  --smoke-canvas <DIR>         Check Canvas drawing and map navigation
  --smoke-minimap <DIR>         Check minimap hide and restore
  --smoke-level-return <DIR>    Check Levels and Canvas return via Esc"
    );
    #[cfg(any(feature = "canvas-grid-trial", feature = "settled-payload-trial"))]
    println!("\nExperimental desktop options:");
    #[cfg(feature = "canvas-grid-trial")]
    println!("  --perf-compact-canvas-grid      Enable the compact Canvas grid trial");
    #[cfg(feature = "settled-payload-trial")]
    println!("  --perf-compact-settled-payload   Enable the compact settled payload trial");
}
