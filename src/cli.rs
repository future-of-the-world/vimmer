//! Native command dispatch. Data commands never initialize Bevy.
mod help;
mod serve;
use crate::{command, convert, gif_export, motion::vma};
use std::{
    error::Error,
    ffi::OsString,
    fs,
    io::{self, IsTerminal, Read, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub fn print_index() {
    Command::Root.print_help();
}

fn is_help(arg: &OsString) -> bool {
    arg == "-h" || arg == "--help"
}

fn value<'a>(cmd: Command, args: &'a [OsString], i: &mut usize, flag: &str) -> Result<&'a str> {
    *i += 1;
    args.get(*i)
        .and_then(|s| s.to_str())
        .ok_or_else(|| cmd.usage_error(format_args!("{flag} requires a value")))
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Op {
    Convert,
    Compile,
    Format,
    Decompile,
    Dump,
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Command {
    Root,
    Serve,
    Vms,
    Vma,
    Data(Op),
}

impl Command {
    fn child(self, arg: &OsString) -> Option<Self> {
        match (self, arg.to_str()?) {
            (Self::Root, "serve") => Some(Self::Serve),
            (Self::Root, "convert") => Some(Self::Data(Op::Convert)),
            (Self::Root, "vms") => Some(Self::Vms),
            (Self::Root, "vma") => Some(Self::Vma),
            (Self::Vms, "compile") => Some(Self::Data(Op::Compile)),
            (Self::Vms, "fmt") => Some(Self::Data(Op::Format)),
            (Self::Vma, "decompile") => Some(Self::Data(Op::Decompile)),
            (Self::Vma, "dump") => Some(Self::Data(Op::Dump)),
            _ => None,
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Root => "vimmer",
            Self::Serve => "vimmer serve",
            Self::Vms => "vimmer vms",
            Self::Vma => "vimmer vma",
            Self::Data(Op::Convert) => "vimmer convert",
            Self::Data(Op::Compile) => "vimmer vms compile",
            Self::Data(Op::Format) => "vimmer vms fmt",
            Self::Data(Op::Decompile) => "vimmer vma decompile",
            Self::Data(Op::Dump) => "vimmer vma dump",
        }
    }

    fn usage_error(self, message: impl std::fmt::Display) -> Box<dyn Error> {
        format!("{message}\nTry `{} --help` for usage.", self.path()).into()
    }
}

pub fn dispatch() -> Result<bool> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let Some((first, rest)) = args.split_first() else {
        return Ok(false);
    };
    if is_help(first) {
        print_index();
        return Ok(true);
    }
    if first == "help" {
        help::show_topic(rest)?;
        return Ok(true);
    }
    let Some(mut cmd) = Command::Root.child(first) else {
        return Ok(false);
    };
    let mut args = rest;
    if matches!(cmd, Command::Vms | Command::Vma) {
        let (sub, rest) = args
            .split_first()
            .ok_or_else(|| cmd.usage_error(format_args!("{} requires a subcommand", cmd.path())))?;
        if is_help(sub) {
            cmd.print_help();
            return Ok(true);
        }
        if cmd == Command::Vma && sub == "compile" {
            return Err("use `vimmer vms compile` to compile Vimmerscript".into());
        }
        cmd = cmd.child(sub).ok_or_else(|| {
            cmd.usage_error(format_args!(
                "unknown subcommand: {}",
                sub.to_string_lossy()
            ))
        })?;
        args = rest;
    }
    if args.iter().any(is_help) {
        cmd.print_help();
    } else {
        match cmd {
            Command::Serve => serve::run(args)?,
            Command::Data(op) => data(op, args)?,
            _ => unreachable!("command groups are resolved above"),
        }
    }
    Ok(true)
}

fn data(op: Op, args: &[OsString]) -> Result<()> {
    let cmd = Command::Data(op);
    let mut paths = Vec::new();
    let mut opts = convert::Options::default();
    let mut image_options = false;
    let mut duration = None;
    let mut budget = vimmer_script::DEFAULT_COMPILE_MOVES;
    let mut i = 0;
    while i < args.len() {
        match args[i].to_str() {
            Some("--max-moves") if op == Op::Compile => {
                budget = value(cmd, args, &mut i, "--max-moves")?
                    .parse()
                    .map_err(|_| cmd.usage_error("--max-moves requires a nonnegative integer"))?;
            }
            Some("--fit") if op == Op::Convert => {
                image_options = true;
                opts.set_fit(value(cmd, args, &mut i, "--fit")?)
                    .map_err(|error| cmd.usage_error(format_args!("invalid --fit: {error}")))?;
            }
            Some("--threshold") if op == Op::Convert => {
                image_options = true;
                opts.threshold = value(cmd, args, &mut i, "--threshold")?
                    .parse()
                    .map_err(|_| cmd.usage_error("--threshold requires an integer from 0 to 255"))?
            }
            Some("--duration") if op == Op::Convert => {
                duration = Some(
                    value(cmd, args, &mut i, "--duration")?
                        .parse::<u16>()
                        .ok()
                        .filter(|n| (1..=30).contains(n))
                        .ok_or_else(|| {
                            cmd.usage_error("--duration requires 1 to 30 whole seconds")
                        })?,
                );
            }
            Some(s) if s.starts_with('-') && s != "-" => {
                return Err(cmd.usage_error(format_args!("unknown option: {s}")));
            }
            _ => paths.push(Path::new(&args[i])),
        }
        i += 1;
    }
    if paths.len() > 2 {
        return Err(cmd.usage_error("expected at most two paths: INPUT and OUTPUT"));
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
    let gif = op == Op::Convert
        && dst
            .and_then(Path::extension)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"));
    if gif {
        if src.is_some_and(|p| {
            !p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("vms"))
        }) {
            return Err(cmd.usage_error("expected INPUT.vms (or stdin) for GIF output"));
        }
        if image_options {
            return Err(cmd.usage_error(
                "--fit and --threshold only apply to image-to-Vimmerscript conversion",
            ));
        }
    } else if duration.is_some() {
        return Err(cmd.usage_error("--duration requires a named .gif output file"));
    }
    let limit = match op {
        Op::Compile | Op::Format => command::MAX_TEXT_BYTES,
        Op::Dump | Op::Decompile => vma::MAX_BINARY,
        Op::Convert if gif => command::MAX_TEXT_BYTES,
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
        Op::Convert if gif => {
            gif_export::from_vms(&input, src, duration.unwrap_or(gif_export::DEFAULT_SECONDS))?
        }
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
