//! System clipboard transport and a bounded, cancelable text-input queue.

use crate::{
    Capture,
    command::{self, Command},
    game::Game,
    motion::{InputSource, Motion, MotionMode},
};
#[cfg(any(test, not(target_arch = "wasm32")))]
use bevy::clipboard::ClipboardRead;
use bevy::{clipboard::Clipboard, prelude::*, window::PrimaryWindow};
use std::collections::VecDeque;

#[derive(Resource, Default)]
pub struct TextBuffer {
    pending: VecDeque<Command>,
    #[cfg(feature = "doom")]
    pub(crate) open_doom: bool,
    #[cfg(any(test, not(target_arch = "wasm32")))]
    clipboard_read: Option<ClipboardRead>,
}

impl TextBuffer {
    pub fn clear(&mut self) {
        self.pending.clear();
        #[cfg(feature = "doom")]
        {
            self.open_doom = false;
        }
        self.cancel_clipboard_read();
    }

    pub fn cancel_clipboard_read(&mut self) {
        #[cfg(any(test, not(target_arch = "wasm32")))]
        {
            self.clipboard_read = None;
        }
    }

    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }

    // Only interactive clipboard transports go through this boundary. URL
    // playback and typed commands must never open a modal plug-in.
    fn clipboard_paste(&mut self, text: &str) {
        #[cfg(feature = "doom")]
        if !self.pending() && crate::doom::is_trigger(text) {
            self.open_doom = true;
            return;
        }
        self.paste(text);
    }

    pub fn paste(&mut self, text: &str) {
        // Never partially apply a valid prefix, nor overwrite in-flight input.
        if self.pending.is_empty()
            && let Some(commands) = command::parse(text)
        {
            self.pending = commands.into();
        }
    }

    pub fn advance(
        &mut self,
        motion: &mut Motion,
        dt: f32,
        focused: bool,
        mode: MotionMode,
        viewport: Vec2,
    ) -> bool {
        let source = InputSource::Paste(focused);
        if motion.moving() || motion.replaying() {
            return motion.tick_mode(dt, &[], [false; 4], source, mode, viewport);
        }
        // Many charges or recording instructions must not freeze a frame.
        for _ in 0..128 {
            let Some(command) = self.pending.pop_front() else {
                break;
            };
            // Let the game's normal lifecycle inspect each live move or whole
            // batch endpoint before admitting another, even with motion=None.
            let was_recording = motion.recording();
            let cycle = matches!(command, Command::Cycle);
            let boundary = matches!(command, Command::Move(_)) && !was_recording;
            let input = command.input(motion);
            let arrival = motion.handle_input(input, 0.0, source, mode, viewport);
            #[cfg(any(target_arch = "wasm32", test))]
            if boundary {
                motion.mark_script_step();
            }
            if boundary || (cycle && was_recording && !motion.recording()) {
                return arrival;
            }
        }
        motion.tick_mode(dt, &[], [false; 4], source, mode, viewport)
    }
}

pub fn modified(keys: &ButtonInput<KeyCode>) -> bool {
    [
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ]
    .into_iter()
    .any(|key| keys.pressed(key))
}

/// Transport is deliberately separate from command interpretation. Tests can
/// exercise identical shortcut routing without touching the operator's clipboard.
#[cfg(any(test, not(target_arch = "wasm32")))]
pub trait ClipboardText {
    fn read_text(&mut self) -> ClipboardRead;
    fn write_text(&mut self, text: &str);
}

fn write_clipboard(clipboard: &mut Clipboard, text: &str) {
    if let Err(error) = clipboard.set_text(text) {
        warn!("Clipboard write failed: {error}");
    }
}

#[cfg(any(test, not(target_arch = "wasm32")))]
impl ClipboardText for Clipboard {
    fn read_text(&mut self) -> ClipboardRead {
        self.fetch_text()
    }

    fn write_text(&mut self, text: &str) {
        write_clipboard(self, text);
    }
}

#[cfg(any(test, not(target_arch = "wasm32")))]
pub fn shortcuts(
    keys: &ButtonInput<KeyCode>,
    motion: &Motion,
    buffer: &mut TextBuffer,
    clipboard: &mut impl ClipboardText,
) {
    if !modified(keys) && keys.just_pressed(KeyCode::KeyC) {
        buffer.clipboard_read = None;
        return;
    }
    if modified(keys) && keys.just_pressed(KeyCode::KeyC) {
        if let Some(text) = motion.last_move_text() {
            clipboard.write_text(text);
        }
    } else if modified(keys)
        && keys.just_pressed(KeyCode::KeyV)
        && !motion.replaying()
        && !buffer.pending()
        && buffer.clipboard_read.is_none()
    {
        buffer.clipboard_read = Some(clipboard.read_text());
    }
    if motion.replaying() {
        buffer.clipboard_read = None;
        return;
    }
    // Releasing the shortcut does not cancel the read. Losing focus before acceptance does.
    if let Some(result) = buffer
        .clipboard_read
        .as_mut()
        .and_then(ClipboardRead::poll_result)
    {
        buffer.clipboard_read = None;
        match result {
            Ok(text) => buffer.clipboard_paste(&text),
            Err(error) => warn!("Clipboard read failed: {error}"),
        }
    }
}

pub fn input(
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
    motion: Res<Motion>,
    mut buffer: ResMut<TextBuffer>,
    mut clipboard: ResMut<Clipboard>,
    capture: Res<Capture>,
    game: Res<Game>,
) {
    // Drain the browser handoff even when input is blocked so it cannot become stale.
    #[cfg(target_arch = "wasm32")]
    let paste = crate::web_input::take_paste();
    if !window.focused || capture.smoke || game.transitioning() {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    shortcuts(&keys, &motion, &mut buffer, &mut *clipboard);
    #[cfg(target_arch = "wasm32")]
    {
        if keys.just_pressed(KeyCode::KeyC) {
            let command = keys.any_pressed([KeyCode::SuperLeft, KeyCode::SuperRight]);
            let control = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
            if command != control
                && !keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight])
                && crate::input::plain_key(&keys)
            {
                if let Some(text) = motion.last_move_text() {
                    write_clipboard(&mut clipboard, text);
                }
            } else if !crate::input::gameplay_modified(&keys) {
                return; // Plain C still cancels playback instead of admitting a paste.
            }
        }
        if !motion.replaying()
            && let Some(text) = paste
        {
            buffer.clipboard_paste(&text);
        }
    }
}
