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

    fn horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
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
    Erase,
    Cycle,
    Move(Direction, Option<Direction>),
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

/// Lex the entire text before handing any command to the live interpreter.
/// Structural validation is separate: live input can leave a cycle open.
pub fn parse(text: &str) -> Result<Vec<Token>, Diagnostic> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(Diagnostic::new(
            "Vimmerscript exceeds the 1 MiB limit",
            0..0,
            None,
        ));
    }
    let mut chars = text.char_indices().filter(|&(_, c)| !ignored(c));
    let mut tokens = Vec::new();
    let (mut quote, mut erase) = (false, false);
    while let Some((start, c)) = chars.next() {
        let mut end = start + c.len_utf8();
        let action = match c {
            'a' => Action::Charge(1),
            's' => Action::Charge(3),
            'd' => Action::Charge(5),
            'f' => Action::MinusHalf,
            '\'' => Action::ReverseInk,
            ';' => Action::Erase,
            'g' => Action::Cycle,
            '(' => {
                let mut pair = [None, None];
                let mut count = 0;
                loop {
                    let (offset, d) = chars.next().ok_or_else(|| {
                        Diagnostic::new(
                            "unclosed diagonal",
                            start..end,
                            Some("close the pair with `)`, for example `(kl)`"),
                        )
                    })?;
                    if d == ')' {
                        end = offset + 1;
                        if count != 2 {
                            return Err(Diagnostic::new(
                                "a diagonal needs exactly two directions",
                                start..end,
                                Some("use perpendicular directions, for example `(kl)`"),
                            ));
                        }
                        break;
                    }
                    let span = offset..offset + d.len_utf8();
                    let dir = Direction::read(d).ok_or_else(|| {
                        Diagnostic::new(
                            "expected a direction inside the diagonal",
                            span.clone(),
                            Some("use only `h`, `j`, `k`, or `l` inside parentheses"),
                        )
                    })?;
                    if count == 2 {
                        return Err(Diagnostic::new(
                            "a diagonal can only contain two directions",
                            span,
                            Some("close the pair with `)` before the next move"),
                        ));
                    }
                    if pair[0]
                        .is_some_and(|first: Direction| first.horizontal() == dir.horizontal())
                    {
                        return Err(Diagnostic::new(
                            "diagonal directions must be perpendicular",
                            span,
                            Some("pair a horizontal direction with a vertical direction"),
                        ));
                    }
                    pair[count] = Some(dir);
                    count += 1;
                }
                Action::Move(pair[0].unwrap(), pair[1])
            }
            ')' => {
                return Err(Diagnostic::new(
                    "unexpected `)`",
                    start..end,
                    Some("a diagonal starts with `(`, for example `(kl)`"),
                ));
            }
            _ => Action::Move(
                Direction::read(c).ok_or_else(|| {
                    let help = match c {
                        '\u{2018}' | '\u{2019}' => {
                            Some("use a straight apostrophe (`'`) to reverse ink")
                        }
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
        match action {
            Action::ReverseInk => quote = true,
            Action::Erase => erase = true,
            Action::Charge(_) | Action::MinusHalf => {}
            _ => (quote, erase) = (false, false),
        }
        if quote && erase {
            return Err(Diagnostic::new(
                "cannot combine `'` and `;` on one move or cycle",
                start..end,
                Some("choose either reverse ink (`'`) or erase (`;`)"),
            ));
        }
        tokens.push(Token {
            action,
            span: start..end,
        });
    }
    Ok(tokens)
}
