//! Human-readable output only. Never reflow a signature, JSON, or file stream.
use std::io::{self, IsTerminal};
use unicode_width::UnicodeWidthStr;

fn columns() -> usize {
    if !io::stdout().is_terminal() {
        return usize::MAX;
    }
    #[cfg(unix)]
    if let Ok(size) = rustix::termios::tcgetwinsize(io::stdout())
        && size.ws_col > 0
    {
        return usize::from(size.ws_col);
    }
    std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(80)
}

pub(super) fn page(text: &str) {
    println!("{}", wrap(text, columns()));
}

// Keep the description under its own column, or stack it below a long label.
// Break only at word boundaries, never in the middle of a flag or example token.
fn wrap(text: &str, width: usize) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.width() <= width {
            lines.push(line.to_string());
            continue;
        }
        let body = line.trim_start();
        let leading = line.len() - body.len();
        let (mut current, rest, indent) = if let Some((key, value)) = body.split_once("  ") {
            let value = value.trim_start();
            let prefix = &line[..line.len() - value.len()];
            if prefix.width() + 16 <= width {
                (prefix.to_owned(), value, prefix.width())
            } else {
                lines.push(format!("  {key}"));
                ("    ".into(), value, 4)
            }
        } else {
            let indent = leading.min(4);
            (" ".repeat(indent), body, indent)
        };
        for word in rest.split_whitespace() {
            if !current.ends_with(' ') && !current.is_empty() {
                if current.width() + 1 + word.width() > width {
                    lines.push(current);
                    current = " ".repeat(indent);
                } else {
                    current.push(' ');
                }
            }
            current.push_str(word);
        }
        lines.push(current);
    }
    lines.join("\n")
}

pub(super) fn fields(rows: &[(&str, String)]) -> String {
    fields_at(rows, columns(), ":")
}

fn fields_at(rows: &[(&str, String)], columns: usize, suffix: &str) -> String {
    let width = rows.iter().map(|(key, _)| key.width()).max().unwrap_or(0);
    rows.iter()
        .map(|(key, value)| {
            if width + suffix.len() + 2 + value.width() > columns {
                // Keep values verbatim, in particular the text about to be signed.
                format!("{key}{suffix}\n{value}")
            } else {
                format!(
                    "{key}{suffix}{}{value}",
                    " ".repeat(width - key.width() + 2)
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn table<const N: usize>(
    headers: [&str; N],
    rows: impl IntoIterator<Item = [String; N]>,
    numeric: &[usize],
) -> String {
    table_at(headers, rows, numeric, columns(), ":")
}

fn table_at<const N: usize>(
    headers: [&str; N],
    rows: impl IntoIterator<Item = [String; N]>,
    numeric: &[usize],
    available: usize,
    suffix: &str,
) -> String {
    let rows: Vec<_> = rows.into_iter().collect();
    let mut widths = headers.map(UnicodeWidthStr::width);
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.width());
        }
    }
    if !rows.is_empty() && widths.iter().sum::<usize>() + 2 * (N - 1) > available {
        return rows
            .into_iter()
            .map(|row| {
                fields_at(
                    &headers.into_iter().zip(row).collect::<Vec<_>>(),
                    available,
                    suffix,
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    std::iter::once(headers.map(str::to_string))
        .chain(rows)
        .map(|row| {
            let mut line = String::new();
            for (i, cell) in row.iter().enumerate() {
                if i > 0 {
                    line.push_str("  ");
                }
                let pad = " ".repeat(widths[i] - cell.width());
                if numeric.contains(&i) {
                    line.push_str(&pad);
                }
                line.push_str(cell);
                if i + 1 < N && !numeric.contains(&i) {
                    line.push_str(&pad);
                }
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Opt-in layout for interactive output. Keep redirected output byte-for-byte plain.
pub(super) mod inset {
    use super::*;

    const MARGIN: &str = "  ";

    fn layout(terminal: bool) -> (usize, &'static str) {
        if terminal {
            (columns().saturating_sub(MARGIN.len()), "")
        } else {
            (usize::MAX, ":")
        }
    }

    pub(in crate::cli) fn fields(rows: &[(&str, String)]) -> String {
        let (width, suffix) = layout(io::stdout().is_terminal());
        fields_at(rows, width, suffix)
    }

    pub(in crate::cli) fn diagnostic_fields(rows: &[(&str, String)]) -> String {
        let (width, suffix) = layout(io::stderr().is_terminal());
        fields_at(rows, width, suffix)
    }

    pub(in crate::cli) fn table<const N: usize>(
        headers: [&str; N],
        rows: impl IntoIterator<Item = [String; N]>,
        numeric: &[usize],
    ) -> String {
        let (width, suffix) = layout(io::stdout().is_terminal());
        table_at(headers, rows, numeric, width, suffix)
    }

    fn frame(text: &str) -> String {
        let mut out = String::new();
        for line in text.lines() {
            if !line.is_empty() {
                out.push_str(MARGIN);
                out.push_str(line);
            }
            out.push('\n');
        }
        out
    }

    pub(in crate::cli) fn gap() {
        if io::stdout().is_terminal() {
            println!();
        }
    }

    pub(in crate::cli) fn margin() -> &'static str {
        if io::stdout().is_terminal() {
            MARGIN
        } else {
            ""
        }
    }

    pub(in crate::cli) fn block(text: &str) {
        gap();
        next(text);
    }

    /// Separate sections even when the output is redirected.
    pub(in crate::cli) fn section(text: &str) {
        if !io::stdout().is_terminal() {
            println!();
        }
        next(text);
    }

    /// Follow a block that already printed its trailing blank line.
    pub(in crate::cli) fn next(text: &str) {
        if io::stdout().is_terminal() {
            println!("{}", frame(text));
        } else {
            println!("{text}");
        }
    }

    pub(in crate::cli) fn diagnostic(text: &str) -> String {
        if io::stderr().is_terminal() {
            format!("\n{}", frame(text))
        } else {
            text.to_owned()
        }
    }

    pub(in crate::cli) fn prompt(label: &str) -> String {
        format!("{MARGIN}{label}")
    }

    #[cfg(test)]
    #[test]
    fn groups_have_one_margin_and_preserve_long_values() {
        let rows = [("Key", "one".into()), ("Value", "0123456789".into())];
        assert_eq!(
            frame(&fields_at(&rows, 10, "")),
            "  Key    one\n  Value\n  0123456789\n"
        );
        let table = table_at(["A", "B"], [["one".into(), "two".into()]], &[], 7, "");
        assert_eq!(frame(&table), "  A  one\n  B  two\n");
        assert_eq!(frame("one\n\ntwo"), "  one\n\n  two\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps_help_without_losing_words_or_splitting_flags() {
        let input = "  --mint-price AMOUNT GRAM  Set the mint price for each drawing";
        for width in [28, 48, 80] {
            let text = wrap(input, width);
            assert!(text.lines().all(|l| l.width() <= width));
            assert!(text.split_whitespace().eq(input.split_whitespace()));
        }
    }
    #[test]
    fn narrow_fields_preserve_values_verbatim() {
        let address = "A".repeat(48);
        assert_eq!(
            fields_at(&[("Address", address.clone())], 55, ":"),
            format!("Address:\n{address}")
        );
    }

    #[test]
    fn properties_start_at_the_margin() {
        assert_eq!(
            fields(&[("State", "Active".into()), ("Network", "testnet".into())]),
            "State:    Active\nNetwork:  testnet"
        );
    }
}
