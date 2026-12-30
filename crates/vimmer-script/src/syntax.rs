use std::{fmt, ops::Range};

pub const MAX_TEXT_BYTES: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Down,
    Up,
    Right,
}

impl Direction {
    fn read(c: char) -> Option<Self> {
        Some(match c {
            'h' => Self::Left,
            'j' => Self::Down,
            'k' => Self::Up,
            'l' => Self::Right,
            _ => return None,
        })
    }

    pub(crate) fn delta(self) -> [i64; 2] {
        match self {
            Self::Left => [-1, 0],
            Self::Down => [0, -1],
            Self::Up => [0, 1],
            Self::Right => [1, 0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Charge(u32),
    MinusHalf,
    ReverseInk,
    Cycle,
    Move(Direction, Option<Direction>),
    Vector([i64; 2]),
}

pub struct Token {
    pub action: Action,
    pub span: Range<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub message: String,
    pub span: Range<usize>,
    pub help: Option<&'static str>,
}

impl Diagnostic {
    pub fn new(message: impl Into<String>, span: Range<usize>, help: Option<&'static str>) -> Self {
        Self {
            message: message.into(),
            span,
            help,
        }
    }

    pub fn render(&self, path: &str, source: &str) -> String {
        let start = self.span.start;
        let before = &source[..start];
        // Count CRLF as one line, and accept LF or CR on their own as well.
        let row = before
            .replace("\r\n", "\n")
            .bytes()
            .filter(|&b| b == b'\n' || b == b'\r')
            .count()
            + 1;
        let line_start = before.rfind(['\r', '\n']).map_or(0, |i| i + 1);
        let line_end = source[start..]
            .find(['\r', '\n'])
            .map_or(source.len(), |i| start + i);
        let column = source[line_start..start].chars().count();
        let marker_len = source[start..self.span.end.min(line_end)]
            .chars()
            .count()
            .max(1);
        // Keep diagnostics readable even on compact, one-line source files.
        let skip = column.saturating_sub(35);
        let line: String = source[line_start..line_end]
            .chars()
            .skip(skip)
            .take(90)
            .collect();
        let excerpt = |s: &str| s.replace('\t', "    ").replace(char::is_control, "?");
        let prefix = if skip == 0 { "" } else { "…" };
        let suffix = if source[line_start..line_end].chars().count() > skip + 90 {
            "…"
        } else {
            ""
        };
        let head: String = line.chars().take(column - skip).collect();
        let pad = excerpt(&head).chars().count() + usize::from(skip != 0);
        let gutter = " ".repeat(row.to_string().len());
        let caret = "^".repeat(marker_len.min(90 - (column - skip)));
        let mut message = format!(
            "error: {}\n{gutter} --> {path}:{row}:{}\n{gutter}  |\n{row}  | {prefix}{}{suffix}\n{gutter}  | {}{caret}",
            self.message,
            column + 1,
            excerpt(&line),
            " ".repeat(pad)
        );
        if let Some(help) = self.help {
            message.push_str(&format!("\n{gutter}  = help: {help}"));
        }
        message
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Diagnostic {}

fn ignored(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// Shared delimiter state for incremental keyboard input and complete text.
/// Each link isolates its cycles. A bare delimiter closes only a matching
/// innermost scope; a pending modifier always starts a nested scope.
#[derive(Debug, Default)]
pub struct LinkState {
    cycles: Vec<usize>,
    charge_halves: Option<u32>,
    reverse: bool,
}

fn charge_amount(c: char) -> u32 {
    match c {
        'a' => 1,
        's' => 3,
        'd' => 5,
        _ => unreachable!(),
    }
}

impl LinkState {
    /// Pending distance inside the current link, in half-cells.
    pub fn distance_halves(&self) -> u32 {
        self.charge_halves.unwrap_or(2)
    }

    pub fn active(&self) -> bool {
        !self.cycles.is_empty()
    }

    /// Evaluate an unfinished link as if its open cycles and links ended here.
    /// The synthetic delimiters never enter the live command stream.
    pub fn preview_delta(&self, group: &str) -> Option<[i64; 2]> {
        if !self.active() || self.charge_halves.is_some() || self.reverse {
            return None;
        }
        let mut closed = group.to_owned();
        for &depth in self.cycles.iter().rev() {
            closed.extend(std::iter::repeat_n('g', depth));
            closed.push(';');
        }
        let tokens = parse_prefix(&closed, true, group.len()).ok()?;
        crate::program::endpoint(tokens, true, group.len()).ok()
    }

    /// Returns true only for a closing semicolon.
    pub fn feed(&mut self, c: char) -> bool {
        if ignored(c) {
            return false;
        }
        let prefixed = self.charge_halves.is_some() || self.reverse;
        match c {
            'a' | 's' | 'd' => {
                self.charge_halves =
                    Some(self.distance_halves().saturating_add(2 * charge_amount(c)));
                return false;
            }
            'f' => {
                self.charge_halves = Some((self.distance_halves() - 1).max(1));
                return false;
            }
            '\'' => {
                self.reverse = !self.reverse;
                return false;
            }
            _ => {}
        }
        self.charge_halves = None;
        self.reverse = false;
        match c {
            ';' if !prefixed && self.cycles.last() == Some(&0) => {
                self.cycles.pop();
                return true;
            }
            ';' => self.cycles.push(0),
            'g' => {
                if let Some(depth) = self.cycles.last_mut() {
                    if *depth == 0 || prefixed {
                        *depth += 1;
                    } else {
                        *depth -= 1;
                    }
                }
            }
            _ => {}
        }
        false
    }
}

/// Lex the entire text before handing any command to the live interpreter.
/// Structural validation is separate: live input can leave a cycle open.
pub fn parse(text: &str) -> Result<Vec<Token>, Diagnostic> {
    let tokens = parse_mode(text, true)?;
    // A paste may leave a cycle open, but must reject a fractional endpoint
    // before any valid prefix reaches the live interpreter.
    let mut charge = 2;
    for token in &tokens {
        match token.action {
            Action::Charge(n) => charge = (charge + 2 * n).min(2 * crate::MAX_COUNTER),
            Action::MinusHalf => charge = (charge - 1).max(1),
            Action::ReverseInk => {}
            Action::Vector(base) => {
                crate::program::scaled_move(base, charge, token)?;
                charge = 2;
            }
            _ => charge = 2,
        }
    }
    Ok(tokens)
}

pub(crate) fn parse_mode(text: &str, live: bool) -> Result<Vec<Token>, Diagnostic> {
    parse_prefix(text, live, text.len())
}

fn parse_prefix(text: &str, live: bool, typed_len: usize) -> Result<Vec<Token>, Diagnostic> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(Diagnostic::new(
            "Vimmerscript exceeds the 1 MiB limit",
            0..0,
            None,
        ));
    }
    let chars = text.char_indices().filter(|&(_, c)| !ignored(c));
    let mut tokens = Vec::new();
    let mut groups = Vec::new();
    let mut links = LinkState::default();
    for (start, c) in chars {
        let end = start + c.len_utf8();
        let close = links.feed(c);
        let action = match c {
            'a' | 's' | 'd' => Action::Charge(charge_amount(c)),
            'f' => Action::MinusHalf,
            '\'' => Action::ReverseInk,
            'g' => Action::Cycle,
            ';' if !close => {
                groups.push((start, tokens.len()));
                continue;
            }
            ';' => {
                let (open, first) = groups.pop().expect("closing an active link");
                if first == tokens.len() {
                    return Err(Diagnostic::new(
                        "empty link",
                        open..end,
                        Some("put Vimmerscript between semicolons"),
                    ));
                }
                let body = tokens.split_off(first);
                // Keep physical direction pairs on the original chord path.
                let action = match body.as_slice() {
                    [
                        Token {
                            action: Action::Move(a, None),
                            ..
                        },
                        Token {
                            action: Action::Move(b, None),
                            ..
                        },
                    ] if a.delta()[0].abs() != b.delta()[0].abs() => Action::Move(*a, Some(*b)),
                    _ => Action::Vector(crate::program::endpoint(body, live, typed_len)?),
                };
                tokens.push(Token {
                    action,
                    span: open..end,
                });
                continue;
            }
            _ => Action::Move(
                Direction::read(c).ok_or_else(|| {
                    let help = match c {
                        '\u{2018}' | '\u{2019}' => {
                            Some("use a straight apostrophe (`'`) to reverse ink")
                        }
                        '(' | ')' => Some("use semicolons for links, for example `;kl;`"),
                        'c' => {
                            Some("`c` interrupts live playback; it is not a Vimmerscript command")
                        }
                        'H' | 'J' | 'K' | 'L' | 'A' | 'S' | 'D' | 'F' | 'G' => {
                            Some("Vimmerscript commands use lowercase letters")
                        }
                        _ => None,
                    };
                    Diagnostic::new(format!("unknown command {c:?}"), start..end, help)
                })?,
                None,
            ),
        };
        tokens.push(Token {
            action,
            span: start..end,
        });
    }
    if let Some((open, _)) = groups.pop() {
        return Err(Diagnostic::new(
            "unclosed link",
            open..open + 1,
            Some("close the link with an unprefixed `;`"),
        ));
    }
    Ok(tokens)
}
