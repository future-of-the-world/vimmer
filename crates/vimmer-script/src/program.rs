use crate::{Action, Diagnostic, MAX_TEXT_BYTES, Point, syntax::Token};

pub const MAX_COUNTER: u32 = 999;
pub const MAX_BATCH_MOVES: usize = 1024;
pub const DEFAULT_COMPILE_MOVES: usize = MAX_TEXT_BYTES + 262_144;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Offline,
    Preview,
}

#[derive(Clone, Copy)]
enum Op {
    Move {
        delta: Point,
        reverse: bool,
    },
    Open {
        count: u32,
        reverse: bool,
        end: usize,
        has_moves: bool,
    },
    Close {
        start: usize,
    },
}

struct Instruction {
    op: Op,
    token: usize,
}

struct Program {
    tokens: Vec<Token>,
    instructions: Vec<Instruction>,
}

impl Program {
    fn read(source: &str, mode: Mode) -> Result<Self, Diagnostic> {
        Self::lower(
            crate::syntax::parse_mode(source, mode == Mode::Preview)?,
            mode,
        )
    }

    fn lower(tokens: Vec<Token>, mode: Mode) -> Result<Self, Diagnostic> {
        let mut instructions: Vec<Instruction> = Vec::new();
        let mut stack = Vec::new();
        // Source is bounded to 1 MiB; each token adds at most ten half-cells.
        let mut distance = 2u32;
        // Cycle counts retain the live counter's per-modifier saturation.
        let mut cycle_distance = 2u32;
        let mut counter_pending = false;
        let mut reverse = false;
        let mut authored = 0;
        let mut move_count = 0;
        for (token, t) in tokens.iter().enumerate() {
            match t.action {
                Action::Charge(n) => {
                    counter_pending = true;
                    distance += n * 2;
                    cycle_distance = (cycle_distance + n * 2).min(MAX_COUNTER * 2);
                    continue;
                }
                Action::MinusHalf => {
                    counter_pending = true;
                    distance = (distance - 1).max(1);
                    cycle_distance = (cycle_distance - 1).max(1);
                    continue;
                }
                Action::ReverseInk => {
                    reverse = !reverse;
                    continue;
                }
                _ => {}
            }
            let op = match t.action {
                Action::Cycle if stack.is_empty() || counter_pending || reverse => {
                    let count = (if mode == Mode::Offline {
                        distance
                    } else {
                        cycle_distance
                    })
                    .div_ceil(2);
                    if stack.is_empty() {
                        authored = usize::from(count > 1);
                    } else {
                        authored += 1;
                    }
                    stack.push((instructions.len(), move_count));
                    Op::Open {
                        count,
                        reverse,
                        end: 0,
                        has_moves: false,
                    }
                }
                Action::Cycle => {
                    let (start, before) = stack.pop().expect("inside a cycle");
                    let end = instructions.len();
                    let Op::Open {
                        end: target,
                        has_moves,
                        ..
                    } = &mut instructions[start].op
                    else {
                        unreachable!()
                    };
                    *target = end;
                    *has_moves = move_count != before;
                    Op::Close { start }
                }
                Action::Move(..) | Action::Vector(_) => {
                    if !stack.is_empty() {
                        authored += 1;
                    }
                    let delta = match t.action {
                        Action::Move(first, second) => {
                            let a = first.delta();
                            let b = second.map_or([0, 0], |d| d.delta());
                            std::array::from_fn(|i| (a[i] + b[i]) * i64::from(distance))
                        }
                        Action::Vector(base) => scaled_move(base, distance, t)?,
                        _ => unreachable!(),
                    };
                    move_count += usize::from(delta != [0, 0]);
                    Op::Move { delta, reverse }
                }
                _ => unreachable!(),
            };
            if mode == Mode::Preview && !stack.is_empty() && authored > MAX_BATCH_MOVES {
                return Err(Diagnostic::new(
                    "cycle exceeds the 1024-instruction recording limit",
                    t.span.clone(),
                    Some("split the drawing into shorter cycles or use plain moves"),
                ));
            }
            instructions.push(Instruction { op, token });
            (distance, cycle_distance, counter_pending, reverse) = (2, 2, false, false);
        }
        if let Some((start, _)) = stack.pop() {
            let token = instructions[start].token;
            return Err(Diagnostic::new(
                "unclosed cycle",
                tokens[token].span.clone(),
                Some(
                    "add an unprefixed `g` to close this cycle; use plain moves if you don't need a cycle",
                ),
            ));
        }
        Ok(Self {
            tokens,
            instructions,
        })
    }
}

/// Both the input vector and the multiplier are in half units.
pub fn scale_vector(base: Point, distance: u32) -> Option<Point> {
    let scaled = base.map(|v| v * i64::from(distance));
    scaled
        .iter()
        .all(|n| n % 2 == 0)
        .then(|| scaled.map(|n| n / 2))
}

pub(crate) fn scaled_move(base: Point, distance: u32, token: &Token) -> Result<Point, Diagnostic> {
    scale_vector(base, distance).ok_or_else(|| {
        Diagnostic::new(
            "movement ends between half-cells",
            token.span.clone(),
            Some("use a whole multiplier or adjust the enclosed movement"),
        )
    })
}

// Groups are reduced inside out by the lexer. Reuse normal cycle resolution,
// but sum displacements rather than rendering or expanding repeated steps.
pub(crate) fn endpoint(
    tokens: Vec<Token>,
    live: bool,
    typed_len: usize,
) -> Result<Point, Diagnostic> {
    let program = Program::lower(tokens, if live { Mode::Preview } else { Mode::Offline })?;
    let mut total = [0i64; 2];
    let mut stack = Vec::new();
    for instruction in program.instructions {
        let delta = match instruction.op {
            Op::Move { delta, .. } => delta,
            Op::Open { count, .. } => {
                stack.push((total, count));
                total = [0; 2];
                continue;
            }
            Op::Close { .. } => {
                let (parent, count) = stack.pop().unwrap();
                // A synthetic close previews the pass being written, not all repeats.
                let count = if program.tokens[instruction.token].span.start >= typed_len {
                    1
                } else {
                    count
                };
                let delta = total.map(|v| v * i64::from(count));
                total = parent;
                delta
            }
        };
        for i in 0..2 {
            total[i] += delta[i];
            if i32::try_from(total[i]).is_err() {
                return Err(Diagnostic::new(
                    "endpoint outside VMA range",
                    program.tokens[instruction.token].span.clone(),
                    None,
                ));
            }
        }
    }
    Ok(total)
}

/// One move or delimiter per line, with its modifiers attached. Whitespace is
/// the only thing that changes: even redundant modifiers are retained.
pub fn format(source: &str) -> Result<String, Diagnostic> {
    let program = Program::read(source, Mode::Offline)?;
    let mut out = String::new();
    let mut from = 0;
    let mut depth = 0;
    for Instruction { op, token } in program.instructions {
        if matches!(op, Op::Close { .. }) {
            depth -= 1;
        }
        if out.len() + depth * 2 + 1 > MAX_TEXT_BYTES {
            return Err(Diagnostic::new(
                "formatted script would exceed the 1 MiB limit",
                0..0,
                None,
            ));
        }
        out.extend(std::iter::repeat_n(' ', depth * 2));
        for t in &program.tokens[from..=token] {
            out.extend(
                source[t.span.clone()]
                    .chars()
                    .filter(|&c| !matches!(c, ' ' | '\t' | '\r' | '\n')),
            );
        }
        out.push('\n');
        if matches!(op, Op::Open { .. }) {
            depth += 1;
        }
        from = token + 1;
    }
    if from != program.tokens.len() {
        for token in &program.tokens[from..] {
            out.push_str(&source[token.span.clone()]);
        }
        out.push('\n');
    }
    if out.len() > MAX_TEXT_BYTES {
        return Err(Diagnostic::new(
            "formatted script would exceed the 1 MiB limit",
            0..0,
            Some("split the source into smaller drawings before formatting"),
        ));
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub from: Point,
    pub to: Point,
    /// Bit 0: draw a line; bit 1: mark the start; bit 2: mark the end.
    pub ink: u8,
}

struct Scope {
    remaining: u32,
    draw: bool,
    mark_edges: bool,
    seen: bool,
}

/// Walk the script on empty terrain in signed half-cells. A single step is
/// buffered so closing an inkless scope can mark its last actual destination.
pub fn trace(
    source: &str,
    max_steps: usize,
    mut visit: impl FnMut(Step),
) -> Result<(), Diagnostic> {
    walk(source, max_steps, Mode::Offline, |step, _| visit(step))
}

/// Offset at which the step can play: the end of the move, or the closing
/// delimiter of its outermost recording. Offsets are UTF-8 byte positions.
#[cfg(any(test, feature = "preview-wasm"))]
pub(crate) fn trace_with_offsets(
    source: &str,
    max_steps: usize,
    mut visit: impl FnMut(Step, usize),
) -> Result<(), Diagnostic> {
    walk(source, max_steps, Mode::Preview, &mut visit)
}

fn walk(
    source: &str,
    max_steps: usize,
    mode: Mode,
    mut visit: impl FnMut(Step, usize),
) -> Result<(), Diagnostic> {
    let program = Program::read(source, mode)?;
    let mut scopes: Vec<Scope> = Vec::new();
    let mut batch_end = None;
    let mut pc = 0;
    let mut totals = 0;
    let mut seen_scopes = 0;
    let mut from = [0, 0];
    let mut last: Option<(Step, usize)> = None;
    while let Some(instruction) = program.instructions.get(pc) {
        pc += 1;
        match instruction.op {
            Op::Move { delta, reverse } => {
                if delta == [0, 0] {
                    continue;
                }
                totals += 1;
                if totals > max_steps {
                    return Err(Diagnostic::new(
                        format!("movement expansion exceeds the {max_steps}-move execution budget"),
                        program.tokens[instruction.token].span.clone(),
                        Some("reduce the number of movements or cycle repetitions"),
                    ));
                }
                if let Some((step, offset)) = last.take() {
                    visit(step, offset);
                }
                let draw = scopes.last().is_none_or(|s| s.draw) ^ reverse;
                let edges = reverse && !draw;
                let mut start = edges;
                for scope in &mut scopes[seen_scopes..] {
                    start |= !scope.seen && scope.mark_edges;
                    scope.seen = true;
                }
                seen_scopes = scopes.len();
                let to = std::array::from_fn(|i| from[i] + delta[i]);
                if to.iter().any(|&n| i32::try_from(n).is_err()) {
                    return Err(Diagnostic::new(
                        "endpoint outside VMA range",
                        program.tokens[instruction.token].span.clone(),
                        None,
                    ));
                }
                last = Some((
                    Step {
                        from,
                        to,
                        ink: u8::from(draw) | (u8::from(start) << 1) | (u8::from(edges) << 2),
                    },
                    batch_end.unwrap_or(program.tokens[instruction.token].span.end),
                ));
                from = to;
            }
            Op::Open {
                count,
                reverse,
                end,
                has_moves,
            } => {
                if !has_moves {
                    pc = end + 1;
                } else {
                    if scopes.is_empty() {
                        batch_end = Some(program.tokens[program.instructions[end].token].span.end);
                    }
                    let draw = scopes.last().is_none_or(|s| s.draw) ^ reverse;
                    scopes.push(Scope {
                        remaining: count,
                        draw,
                        mark_edges: reverse && !draw,
                        seen: false,
                    });
                }
            }
            Op::Close { start } => {
                let scope = scopes.last_mut().expect("closed program");
                if scope.remaining > 1 {
                    scope.remaining -= 1;
                    pc = start + 1;
                } else {
                    if scopes.pop().is_some_and(|s| s.mark_edges) {
                        last.as_mut().expect("nonempty scope").0.ink |= 4;
                    }
                    seen_scopes = seen_scopes.min(scopes.len());
                    if scopes.is_empty() {
                        batch_end = None;
                    }
                }
            }
        }
    }
    if let Some((step, offset)) = last {
        visit(step, offset);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_resolve_to_one_move_without_inner_ink() {
        for (source, to, ink) in [
            (";fhak;", [-1, 4], 1),
            (";agklgl;", [6, 4], 1),
            ("a;akll;", [8, 8], 1),
            ("f;akl;", [1, 2], 1),
            (";'akl;", [2, 4], 1),
            ("';akl;", [2, 4], 6),
            (";hl;;kk;", [0, 4], 1),
            ("a;kl;", [4, 4], 1),
            (";fgjg;", [0, -2], 1),
            (";a;akl;l;", [6, 8], 1),
            (";f;akl;l;", [3, 2], 1),
            (";g;kl;jg;", [2, 0], 1),
            (";';akl;h;", [0, 4], 1),
            (";f;hsj;aglg;", [3, -4], 1),
        ] {
            let mut steps = Vec::new();
            trace(source, 1, |s| steps.push(s)).unwrap();
            assert_eq!(
                steps,
                [Step {
                    from: [0, 0],
                    to,
                    ink
                }],
                "{source}"
            );
        }
        for source in [
            "(kl)",
            ";;",
            ";l2;",
            ";gl;",
            ";a;kl;",
            ";k",
            "f;fkl;",
            ";dgdgdgdgdgdgdgdgdgdgdgdglgggggggggggg;",
        ] {
            assert!(trace(source, 1, |_| {}).is_err(), "{source}");
        }
        let mut offsets = Vec::new();
        trace_with_offsets(";akl;g;hh;g", 2, |_, i| offsets.push(i)).unwrap();
        assert_eq!(offsets, [5, 11]);
    }

    #[test]
    fn formatter_preserves_tokens_and_is_idempotent() {
        for (source, expected) in [
            ("ljl k", "l\nj\nl\nk\n"),
            (
                "ag sg a; k l ; a;jl;g 'g sfk dddh gg",
                "ag\n  sg\n    a;kl;\n    a;jl;\n  g\n  'g\n    sfk\n    dddh\n  g\ng\n",
            ),
            ("g l ''g f", "g\n  l\n''g\nf\n"),
            (" \t\r\n", ""),
        ] {
            let formatted = format(source).unwrap();
            assert_eq!(formatted, expected);
            assert_eq!(format(&formatted).unwrap(), formatted);
            let actions = |text| {
                crate::parse(text)
                    .unwrap()
                    .into_iter()
                    .map(|t| t.action)
                    .collect::<Vec<_>>()
            };
            assert_eq!(actions(source), actions(&formatted));
        }
    }

    #[test]
    fn practice_offsets_wait_for_diagonals_and_outermost_cycle_closures() {
        let source = "l ; k l ; ag 'g l g k g h";
        let mut offsets = Vec::new();
        trace_with_offsets(source, 10, |_, offset| offsets.push(&source[..offset])).unwrap();
        assert_eq!(
            offsets,
            [
                "l",
                "l ; k l ;",
                "l ; k l ; ag 'g l g k g",
                "l ; k l ; ag 'g l g k g",
                "l ; k l ; ag 'g l g k g",
                "l ; k l ; ag 'g l g k g",
                source,
            ]
        );
    }

    #[test]
    fn charged_cycle_still_saturates_before_half_modifiers() {
        let mut moves = 0;
        trace_with_offsets(&format!("{}ffglg", "d".repeat(200)), 999, |_, _| moves += 1).unwrap();
        assert_eq!(moves, 998);
    }

    #[test]
    fn rejects_long_moves_beyond_signed_half_cell_coordinates() {
        let source = format!("{}g{}lg", "d".repeat(200), "d".repeat(300_000));
        assert_eq!(
            trace(&source, 999, |_| {}).unwrap_err().message,
            "endpoint outside VMA range"
        );
    }

    #[test]
    fn expansion_budget_and_empty_cycles_are_bounded() {
        let mut steps = Vec::new();
        let charged = "d".repeat(200);
        trace(&format!("{charged}g{charged}gggl"), 2, |step| {
            steps.push(step)
        })
        .unwrap();
        assert_eq!(steps.len(), 1);
        assert!(trace(&format!("{charged}glg"), 2, |_| {}).is_err());
    }
}
