//! Native command dispatch. Data commands never initialize Bevy.
mod convert;
mod serve;
use crate::{command, motion::vma};
use std::{
    error::Error,
    ffi::OsString,
    fs,
    io::{self, IsTerminal, Read, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const STREAMS: &str = "Paths are positional: omitted INPUT or - reads stdin; omitted OUTPUT or - writes stdout. A single path is INPUT. Named outputs replace existing files. Diagnostics go to stderr.";
const VMS: &str = "vimmer vms compile [INPUT [OUTPUT]]   Compile UTF-8 Vimmerscript to binary VMA\nvimmer vms fmt [INPUT [OUTPUT]]       Format Vimmerscript (a single named file is updated in place)";
const FMT: &str = "vimmer vms fmt [INPUT [OUTPUT]]\nNamed paths must end in .vms. A single named INPUT is formatted in place. Use INPUT - to print it without changing the file.";
const VMA: &str = "vimmer vma decompile [INPUT [OUTPUT]] Generate verified replayable Vimmerscript\nvimmer vma dump [INPUT [OUTPUT]]    Print stroke endpoints as text";
const COMPILE: &str = "vimmer vms compile [INPUT [OUTPUT]] [--max-moves N]\nN is the maximum number of executed moves (default 1310720); exceeding it rejects the drawing.\nNamed paths must end in .vms and .vma respectively. Binary output needs a file or pipe, not a terminal.\nExample: printf 'kljh\\n' | vimmer vms compile - square.vma";
const DECOMPILE: &str = "vimmer vma decompile [INPUT [OUTPUT]]\nRead binary VMA and write editable Vimmerscript. Recompilation must reproduce the geometry exactly.\nExample: vimmer vma decompile portrait.vma > portrait.vms";
const DUMP: &str = "vimmer vma dump [INPUT [OUTPUT]]\nWrite x1 y1 x2 y2, one stroke per line in signed half-cells, not the original script.\nExample: vimmer vma dump < square.vma > strokes.txt";
pub fn print_index() {
    println!(
        "vimmer [DESKTOP_OPTIONS]   Launch the desktop app\nvimmer serve [OPTIONS]     Serve the embedded web app\nvimmer convert [INPUT [OUTPUT]] [OPTIONS]   Interpret a JPEG/PNG as Vimmerscript\n{VMS}\n{VMA}\nUse -h or --help at any command level."
    );
    #[cfg(feature = "palette-grid-trial")]
    println!("--perf-compact-palette-grid   Enable compact palette grid trial");
    #[cfg(feature = "settled-payload-trial")]
    println!("--perf-compact-settled-payload   Enable compact settled payload trial");
}
fn help(args: &[OsString]) -> bool {
    args.iter().any(|s| s == "-h" || s == "--help")
}
fn value<'a>(args: &'a [OsString], i: &mut usize, flag: &str) -> Result<&'a str> {
    *i += 1;
    args.get(*i)
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("{flag} requires a value").into())
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Op {
    Convert,
    Compile,
    Format,
    Decompile,
    Dump,
}
pub fn dispatch() -> Result<bool> {
    let mut iter = std::env::args_os().skip(1);
    let first = iter.next();
    let args: Vec<_> = iter.collect();
    match first.as_deref().and_then(|s| s.to_str()) {
        Some("serve") => {
            if help(&args) {
                println!("{}", serve::HELP)
            } else {
                serve::run(&args)?
            }
        }
        Some("convert") => data(Op::Convert, &args)?,
        Some("vms") => match args.split_first() {
            Some((cmd, rest)) if cmd == "compile" => data(Op::Compile, rest)?,
            Some((cmd, rest)) if cmd == "fmt" => data(Op::Format, rest)?,
            Some((cmd, _)) if cmd == "-h" || cmd == "--help" => println!("{VMS}"),
            _ => return Err(VMS.into()),
        },
        Some("vma") => match args.split_first() {
            Some((cmd, _)) if cmd == "compile" => {
                return Err("use `vimmer vms compile` to compile Vimmerscript".into());
            }
            Some((cmd, rest)) if cmd == "dump" => data(Op::Dump, rest)?,
            Some((cmd, rest)) if cmd == "decompile" => data(Op::Decompile, rest)?,
            Some((cmd, _)) if cmd == "-h" || cmd == "--help" => println!("{VMA}\n{STREAMS}"),
            _ => return Err(VMA.into()),
        },
        _ => return Ok(false),
    }
    Ok(true)
}
fn data(op: Op, args: &[OsString]) -> Result<()> {
    if help(args) {
        println!(
            "{}\n{}",
            match op {
                Op::Convert => convert::HELP,
                Op::Compile => COMPILE,
                Op::Format => FMT,
                Op::Dump => DUMP,
                Op::Decompile => DECOMPILE,
            },
            if op == Op::Format {
                "Omit INPUT or use - to read stdin; use - for stdout. Diagnostics go to stderr."
            } else {
                STREAMS
            }
        );
        return Ok(());
    }
    let mut paths = Vec::new();
    let mut opts = convert::Options::default();
    let mut budget = vimmer_script::DEFAULT_COMPILE_MOVES;
    let mut i = 0;
    while i < args.len() {
        match args[i].to_str() {
            Some("--max-moves") if op == Op::Compile => {
                budget = value(args, &mut i, "--max-moves")?
                    .parse()
                    .map_err(|_| "--max-moves requires a nonnegative integer")?;
            }
            Some("--fit") if op == Op::Convert => opts.set_fit(value(args, &mut i, "--fit")?)?,
            Some("--threshold") if op == Op::Convert => {
                opts.threshold = value(args, &mut i, "--threshold")?
                    .parse()
                    .map_err(|_| "--threshold requires 0..255")?
            }
            Some(s) if s.starts_with('-') && s != "-" => {
                return Err(format!("unknown option: {s}").into());
            }
            _ => paths.push(Path::new(&args[i])),
        }
        i += 1;
    }
    if paths.len() > 2 {
        return Err("expected at most INPUT OUTPUT".into());
    }
    let src = paths.first().copied().filter(|p| *p != Path::new("-"));
    let dst = paths.get(1).copied().filter(|p| *p != Path::new("-"));
    if let (Some(src), Some(dst)) = (src, dst)
        && dst.try_exists()?
        && same_file::is_same_file(src, dst)?
    {
        return Err("input and output are the same file".into());
    }
    if matches!(op, Op::Compile | Op::Format) {
        let extension = if op == Op::Compile { "vma" } else { "vms" };
        if src.is_some_and(|p| p.extension().is_none_or(|e| e != "vms"))
            || dst.is_some_and(|p| p.extension().is_none_or(|e| e != extension))
        {
            return Err(format!("expected INPUT.vms OUTPUT.{extension}").into());
        }
    }
    let limit = match op {
        Op::Compile | Op::Format => command::MAX_TEXT_BYTES,
        Op::Dump | Op::Decompile => vma::MAX_BINARY,
        Op::Convert => 64 << 20,
    };
    let reader: Box<dyn Read> = match src {
        Some(p) => Box::new(fs::File::open(p)?),
        None => Box::new(io::stdin().lock()),
    };
    let mut input = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut input)?;
    if input.len() > limit {
        return Err("input too large".into());
    }
    let output = match op {
        Op::Compile | Op::Format => {
            let name = src.map_or_else(|| "<stdin>".into(), Path::to_string_lossy);
            let source = std::str::from_utf8(&input).map_err(|err| {
                let offset = err.valid_up_to();
                let prefix = std::str::from_utf8(&input[..offset]).expect("valid UTF-8 prefix");
                vimmer_script::Diagnostic::new("source is not valid UTF-8", offset..offset, None)
                    .render(&name, prefix)
            })?;
            let output = if op == Op::Compile {
                vma::compile_with_budget(source, budget)
            } else {
                vimmer_script::format(source).map(String::into_bytes)
            };
            output.map_err(|error| error.render(&name, source))?
        }
        Op::Dump => vma::dump_text(&input)?,
        Op::Decompile => vma::decompile(&input)?.into_bytes(),
        Op::Convert => convert::render(&input, opts)?.into_bytes(),
    };
    if op == Op::Compile && dst.is_none() && io::stdout().is_terminal() {
        return Err(
            "refusing binary output to terminal: name an output file or redirect stdout".into(),
        );
    }
    let in_place = op == Op::Format && paths.len() == 1 && src.is_some();
    if in_place && output == input {
        return Ok(());
    }
    match dst.or(if in_place { src } else { None }) {
        Some(p) => fs::write(p, output)?,
        None => {
            let mut out = io::stdout().lock();
            out.write_all(&output)?;
            out.flush()?;
        }
    }
    Ok(())
}
