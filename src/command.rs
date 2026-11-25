//! Text is an input adapter, not a second movement interpreter.

use crate::motion::{Direction, Motion, MotionMode};
use bevy::prelude::*;

/// The resolved input shared by physical keys, pointer controls and pasted text.
#[derive(Default)]
pub struct CommandInput {
    pub charge: u32,
    pub interrupt: bool,
    pub minus_half: bool,
    pub toggle_pen: bool,
    pub motion_presses: u8,
    pub cycle: bool,
    pub g_root: bool,
    pub recording: bool,
    pub recording_started: bool,
    pub cycle_start: bool,
    pub cycle_end: bool,
    pub prior: Vec<Direction>,
    pub presses: Vec<Direction>,
    pub down: [bool; 4],
}

impl Motion {
    pub fn handle_input(
        &mut self,
        mut input: CommandInput,
        dt: f32,
        focused: bool,
        mode: MotionMode,
        viewport: Vec2,
    ) -> bool {
        if focused {
            if input.cycle && !input.interrupt {
                self.record_prior(std::mem::take(&mut input.prior));
            }
            self.add_speed(input.charge);
            if input.interrupt {
                self.interrupt();
                return false;
            }
            if input.minus_half {
                self.subtract_half();
            }
            if input.cycle {
                self.resolve_g(&mut input);
            }
        }
        self.hold_input(input.recording, input.recording_started);
        self.cycle_input(input.cycle_start, input.cycle_end, input.prior);
        if input.g_root {
            self.mark_g_root();
        }
        self.motion_input(if focused { input.motion_presses } else { 0 });
        self.pen_input(focused && input.toggle_pen);
        self.tick_mode(dt, &input.presses, input.down, focused, mode, viewport)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Charge(u32),
    Interrupt,
    MinusHalf,
    TogglePen,
    ChangeMotion,
    Cycle,
    #[cfg(test)]
    Record,
    #[cfg(test)]
    Open,
    #[cfg(test)]
    Close,
    Move(Vec<Direction>),
}

impl Command {
    pub fn input(self, motion: &mut Motion) -> CommandInput {
        let mut input = CommandInput {
            recording: motion.recording(),
            ..default()
        };
        match self {
            Self::Charge(amount) => input.charge = amount,
            Self::Interrupt => input.interrupt = true,
            Self::MinusHalf => input.minus_half = true,
            Self::TogglePen => input.toggle_pen = true,
            Self::ChangeMotion => input.motion_presses = 1,
            Self::Cycle => input.cycle = true,
            #[cfg(test)]
            Self::Record => {
                input.recording_started = !motion.recording();
                input.recording = input.recording_started;
            }
            #[cfg(test)]
            Self::Open => input.cycle_start = motion.recording(),
            #[cfg(test)]
            Self::Close => input.cycle_end = motion.recording(),
            Self::Move(directions) => input.presses = directions,
        }
        input
    }
}

fn direction(c: char) -> Option<Direction> {
    match c {
        'h' => Some(Direction::Left),
        'j' => Some(Direction::Down),
        'k' => Some(Direction::Up),
        'l' => Some(Direction::Right),
        _ => None,
    }
}

/// Validate the entire text before exposing any command. Only the four specified
/// whitespace characters are ignored; Unicode whitespace is not silently accepted.
/// Bound clipboard allocation/work as well as the existing recorded-program size.
pub fn parse(text: &str) -> Option<Vec<Command>> {
    const MAX_TEXT_BYTES: usize = 1024 * 1024;
    if text.len() > MAX_TEXT_BYTES {
        return None;
    }
    let mut chars = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'));
    let mut commands = Vec::new();
    while let Some(c) = chars.next() {
        commands.push(match c {
            'a' => Command::Charge(1),
            's' => Command::Charge(3),
            'd' => Command::Charge(5),
            'c' => Command::Interrupt,
            'f' => Command::MinusHalf,
            ';' => Command::TogglePen,
            'r' => Command::ChangeMotion,
            'g' => Command::Cycle,
            '(' => {
                let mut directions = Vec::new();
                loop {
                    let c = chars.next()?;
                    if c == ')' {
                        break;
                    }
                    let d = direction(c)?;
                    if directions.contains(&d) {
                        return None;
                    }
                    directions.push(d);
                }
                // A group is exactly one diagonal, never an ambiguous sequence,
                // duplicate direction or cancelling pair of opposite keys.
                if directions.len() != 2 || directions[0].delta().dot(directions[1].delta()) != 0.0
                {
                    return None;
                }
                Command::Move(directions)
            }
            c => Command::Move(vec![direction(c)?]),
        });
    }
    Some(commands)
}

pub fn write_charge(text: &mut String, charge: u32) {
    let mut extra = charge - 1;
    for (letter, amount) in [('d', 5), ('s', 3), ('a', 1)] {
        while extra >= amount {
            text.push(letter);
            extra -= amount;
        }
    }
}

pub fn write_direction(text: &mut String, direction: Vec2) {
    let diagonal = direction.x != 0.0 && direction.y != 0.0;
    if diagonal {
        text.push('(');
    }
    for (active, letter) in [
        (direction.x < 0.0, 'h'),
        (direction.y < 0.0, 'j'),
        (direction.y > 0.0, 'k'),
        (direction.x > 0.0, 'l'),
    ] {
        if active {
            text.push(letter);
        }
    }
    if diagonal {
        text.push(')');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_is_removed_before_parsing_and_diagonals_remain_one_command() {
        assert_eq!(parse(" g\t d\r g\n ( k l ) g g "), parse("gdg(kl)gg"));
        assert_eq!(
            parse("(kl)kl"),
            Some(vec![
                Command::Move(vec![Direction::Up, Direction::Right]),
                Command::Move(vec![Direction::Up]),
                Command::Move(vec![Direction::Right]),
            ])
        );
    }

    #[test]
    fn invalid_suffixes_unicode_and_malformed_groups_reject_the_whole_input() {
        for text in [
            "j!", "gjlgx", "u", "p", "J", "G", "j\u{a0}", "j\u{b}", "j\u{c}", "j🦀", "(kl", "kl)",
            "()", "(k)", "(kk)", "(hl)", "(jk)", "((kl))", "(kcl)", "(hjk)",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        assert_eq!(parse(" \t\r\n"), Some(Vec::new()));
        assert!(parse(&"j".repeat(1024 * 1024 + 1)).is_none());
    }

    #[test]
    fn recording_minus_half_and_interruption_have_distinct_text_commands() {
        assert_eq!(
            parse("gfc"),
            Some(vec![Command::Cycle, Command::MinusHalf, Command::Interrupt])
        );
    }

    #[test]
    fn every_counter_value_and_diagonal_has_a_valid_letter_representation() {
        for charge in 1..=crate::motion::MAX_COUNTER {
            let mut text = String::new();
            write_charge(&mut text, charge);
            let sum: u32 = parse(&text)
                .unwrap()
                .iter()
                .map(|c| match c {
                    Command::Charge(amount) => *amount,
                    _ => panic!("charge contains only charging commands"),
                })
                .sum();
            assert_eq!(sum + 1, charge);
        }
        for x in [-1.0, 0.0, 1.0] {
            for y in [-1.0, 0.0, 1.0] {
                if x == 0.0 && y == 0.0 {
                    continue;
                }
                let mut text = String::new();
                write_direction(&mut text, Vec2::new(x, y));
                assert_eq!(parse(&text).unwrap().len(), 1);
            }
        }
    }
}
