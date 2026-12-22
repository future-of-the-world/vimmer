//! Native command dispatch. Data commands never initialize Bevy.
mod collection;
mod conversion;
mod display;
mod help;
mod wallet;
use conversion::{Input, Output};
mod serve;
use crate::{command, convert, motion::vma};
use std::{
    borrow::Cow,
    error::Error,
    ffi::OsString,
    fs,
    io::{self, IsTerminal, Read, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// Explicit refresh fails with a nonzero status even in quiet mode. Only
// --verbose requests diagnostics, which the view renders alongside timestamps.
#[derive(Debug)]
struct SyncFailed;
impl std::fmt::Display for SyncFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Wallet synchronization failed")
    }
}
impl Error for SyncFailed {}

// Already includes severity and any command-specific layout.
#[derive(Debug)]
struct RenderedDiagnostic(String);
impl std::fmt::Display for RenderedDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl Error for RenderedDiagnostic {}

pub fn report(error: &(dyn Error + 'static)) {
    if error.is::<SyncFailed>() {
        return;
    }
    if error.is::<RenderedDiagnostic>() {
        eprintln!("{error}");
    } else if error.is::<vimmer_wallet::Warning>() {
        eprintln!("Warning: {error}");
    } else {
        eprintln!("Error: {error}");
    }
}

fn file_problem(operation: &str, path: &Path, error: io::Error) -> String {
    let action = match error.kind() {
        io::ErrorKind::NotFound => "Check the filename and parent directory.",
        io::ErrorKind::PermissionDenied => "Check file and directory permissions.",
        io::ErrorKind::IsADirectory => "Specify a file, not a directory.",
        io::ErrorKind::StorageFull => "Free space on the destination volume.",
        _ => "Check the path and filesystem.",
    };
    format!("Cannot {operation}.\n\nFile:    {path:?}\nReason:  {error}\n\n{action}")
}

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
    Format,
    Dump,
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Command {
    Root,
    Wallet,
    Collection,
    Serve,
    Vms,
    Vma,
    Data(Op),
}

impl Command {
    fn child(self, arg: &OsString) -> Option<Self> {
        match (self, arg.to_str()?) {
            (Self::Root, "collection") => Some(Self::Collection),
            (Self::Root, "wallet") => Some(Self::Wallet),
            (Self::Root, "serve") => Some(Self::Serve),
            (Self::Root, "convert") => Some(Self::Data(Op::Convert)),
            (Self::Root, "vms") => Some(Self::Vms),
            (Self::Root, "vma") => Some(Self::Vma),
            (Self::Vms, "fmt") => Some(Self::Data(Op::Format)),
            (Self::Vma, "dump") => Some(Self::Data(Op::Dump)),
            _ => None,
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Root => "vimmer",
            Self::Wallet => "vimmer wallet",
            Self::Collection => "vimmer collection",
            Self::Serve => "vimmer serve",
            Self::Vms => "vimmer vms",
            Self::Vma => "vimmer vma",
            Self::Data(Op::Convert) => "vimmer convert",
            Self::Data(Op::Format) => "vimmer vms fmt",
            Self::Data(Op::Dump) => "vimmer vma dump",
        }
    }

    fn named<'a>(self, args: &'a [&'a str]) -> Result<Option<(&'a str, &'a [&'a str])>> {
        match args {
            ["--name", name, rest @ ..] => {
                vimmer_wallet::validate_name(name)?;
                Ok(Some((name, rest)))
            }
            ["--name"] => Err(self.usage_error("--name requires a name")),
            _ => Ok(None),
        }
    }

    fn usage_error(self, message: impl std::fmt::Display) -> Box<dyn Error> {
        format!("{message}\n\nTry `{} --help` for usage.", self.path()).into()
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
    if cmd == Command::Collection {
        collection::run(rest)?;
        return Ok(true);
    }
    if cmd == Command::Wallet {
        wallet::run(rest)?;
        return Ok(true);
    }
    let mut args = rest;
    if matches!(cmd, Command::Vms | Command::Vma) {
        let (sub, rest) = args
            .split_first()
            .ok_or_else(|| cmd.usage_error(format_args!("{} requires a subcommand", cmd.path())))?;
        if is_help(sub) {
            cmd.print_help();
            return Ok(true);
        }
        if matches!(sub.to_str(), Some("compile" | "decompile")) {
            return Err(Command::Data(Op::Convert)
                .usage_error("use vimmer convert with input and output filenames"));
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

fn decode_source<'a>(input: &'a [u8], name: &str) -> Result<&'a str> {
    let source = std::str::from_utf8(input).map_err(|err| {
        let offset = err.valid_up_to();
        let prefix = std::str::from_utf8(&input[..offset]).expect("valid UTF-8 prefix");
        RenderedDiagnostic(
            vimmer_script::Diagnostic::new("source is not valid UTF-8", offset..offset, None)
                .render(name, prefix),
        )
    })?;
    Ok(source)
}

fn data(op: Op, args: &[OsString]) -> Result<()> {
    let cmd = Command::Data(op);
    let mut paths = Vec::new();
    let mut opts = convert::Options::default();
    let (mut text, mut fit, mut threshold) = (false, None, false);
    let (mut from, mut to, mut budget) = (None, None, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].to_str() {
            Some("--from") if op == Op::Convert => {
                from = Some(Input::parse(value(cmd, args, &mut i, "--from")?)?);
            }
            Some("--to") if op == Op::Convert => {
                to = Some(Output::parse(value(cmd, args, &mut i, "--to")?)?);
            }
            Some("--max-moves") if op == Op::Convert => {
                budget = Some(
                    value(cmd, args, &mut i, "--max-moves")?
                        .parse()
                        .map_err(|_| {
                            cmd.usage_error("--max-moves requires a nonnegative integer")
                        })?,
                );
            }
            Some("--text") if op == Op::Convert => text = true,
            Some("--fit") if op == Op::Convert => {
                fit = Some(
                    convert::parse_fit(value(cmd, args, &mut i, "--fit")?)
                        .map_err(|error| cmd.usage_error(format_args!("invalid --fit: {error}")))?,
                );
            }
            Some("--threshold") if op == Op::Convert => {
                threshold = true;
                opts.threshold = value(cmd, args, &mut i, "--threshold")?
                    .parse()
                    .map_err(|_| cmd.usage_error("--threshold requires an integer from 0 to 255"))?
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
        && dst
            .try_exists()
            .map_err(|e| file_problem("inspect output", dst, e))?
        && same_file::is_same_file(src, dst)
            .map_err(|e| file_problem("compare input and output", src, e))?
    {
        return Err(format!(
            "Input and output are the same file: {src:?}. Choose a different output path."
        )
        .into());
    }
    if op == Op::Format
        && [src, dst]
            .into_iter()
            .flatten()
            .any(|p| p.extension().is_none_or(|e| e != "vms"))
    {
        return Err(cmd.usage_error(
            "Formatting requires .vms filenames. Use - for standard input or output.",
        ));
    }
    let kind = match op {
        Op::Format => Input::Vms,
        Op::Dump => Input::Vma,
        Op::Convert => Input::resolve(src, from, text)?,
    };
    let target = match op {
        Op::Convert => Output::resolve(dst, to, kind)?,
        _ => Output::Vms,
    };
    if op == Op::Convert {
        if threshold && kind != Input::Image {
            return Err(cmd.usage_error("--threshold applies to images, not --text or drawings"));
        }
        if fit.is_some() && matches!(kind, Input::Vms | Input::Vma) {
            return Err(cmd.usage_error("--fit applies to images or text"));
        }
        if budget.is_some() && (kind == Input::Vma || target == Output::Vms) {
            return Err(cmd.usage_error("--max-moves requires compilation"));
        }
        if target.binary() && dst.is_none() && io::stdout().is_terminal() {
            return Err(
                "refusing binary output to terminal: name an output file or redirect stdout".into(),
            );
        }
    }
    let limit = match kind {
        Input::Vms => command::MAX_TEXT_BYTES,
        Input::Vma => vma::MAX_BINARY,
        Input::Text => convert::text::MAX_TEXT_BYTES,
        Input::Image => 64 << 20,
    };
    let reader: Box<dyn Read> = match src {
        Some(p) => Box::new(fs::File::open(p).map_err(|e| file_problem("open input file", p, e))?),
        None => Box::new(io::stdin().lock()),
    };
    let mut input = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut input)
        .map_err(|e| match src {
            Some(p) => file_problem("read input file", p, e),
            None => format!("Cannot read standard input: {e}"),
        })?;
    if input.len() > limit {
        return Err(format!("Input too large. Reduce the input to at most {limit} bytes.").into());
    }
    if kind == Input::Image
        && fit.is_none()
        && !threshold
        && budget.is_none()
        && let Some(output) = target.restore(&input)?
    {
        return write_output(dst, &output);
    }
    let name = src.map_or_else(|| "<stdin>".into(), Path::to_string_lossy);
    let output = match op {
        Op::Dump => vma::dump_text(&input).map_err(|e| {
            format!(
                "Cannot decode {name:?} as VMA.\n\nReason:  {e}\n\nUse a compiled .vma drawing."
            )
        })?,
        Op::Format => {
            let source = decode_source(&input, &name)?;
            vimmer_script::format(source)
                .map_err(|e| RenderedDiagnostic(e.render(&name, source)))?
                .into_bytes()
        }
        Op::Convert if kind == Input::Vma => target
            .export(&input)
            .map_err(|e| format!("Cannot convert VMA input {name:?}.\n\nReason:  {e}"))?,
        Op::Convert => {
            let source = match kind {
                Input::Image => {
                    opts.fit = fit.unwrap_or(opts.fit);
                    Cow::Owned(convert::render(&input, opts).map_err(|e|format!("Cannot import image {name:?}.\n\nReason:  {e}\n\nSee `vimmer convert --help` for image formats and limits."))?)
                }
                Input::Text => {
                    let default = convert::text::DEFAULT_FIT;
                    Cow::Owned(convert::text::render(
                        &input,
                        fit.unwrap_or((default, default)),
                    )?)
                }
                Input::Vms => Cow::Borrowed(decode_source(&input, &name)?),
                Input::Vma => unreachable!(),
            };
            if target == Output::Vms {
                source.into_owned().into_bytes()
            } else {
                let bytes = vma::compile_with_budget(
                    &source,
                    budget.unwrap_or(vimmer_script::DEFAULT_COMPILE_MOVES),
                )
                .map_err(|e| RenderedDiagnostic(e.render(&name, &source)))?;
                if target == Output::Vma {
                    bytes
                } else {
                    target.export(&bytes)?
                }
            }
        }
    };
    let in_place = op == Op::Format && paths.len() == 1 && src.is_some();
    if in_place && output == input {
        return Ok(());
    }
    write_output(dst.or(if in_place { src } else { None }), &output)
}

fn write_output(dst: Option<&Path>, output: &[u8]) -> Result<()> {
    match dst {
        Some(p) => fs::write(p, output).map_err(|e| file_problem("write output file", p, e))?,
        None => {
            let mut out = io::stdout().lock();
            out.write_all(output)
                .and_then(|_| out.flush())
                .map_err(|e| format!("Cannot write standard output: {e}"))?;
        }
    }
    Ok(())
}
