//! Clipboard transport and the bounded, cancelable Vimmerscript input queue.

use crate::{
    Capture,
    command::{self, Command},
    game::Game,
    motion::{InputSource, Motion, MotionMode, STALL_SECONDS},
};
#[cfg(any(test, not(target_arch = "wasm32")))]
use bevy::clipboard::ClipboardRead;
use bevy::{clipboard::Clipboard, prelude::*, window::PrimaryWindow};
use std::collections::VecDeque;

pub(crate) const PLAYBACK_RATES: [u8; 5] = [1, 2, 3, 5, 10];

pub(crate) enum ClipboardCommands {
    Script(Vec<Command>),
    Svg(Vec<u8>),
    #[cfg(feature = "doom")]
    Doom,
}

impl ClipboardCommands {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        // Only interactive clipboard transports recognize this modal command.
        #[cfg(feature = "doom")]
        if crate::doom::is_trigger(text) {
            return Some(Self::Doom);
        }
        command::parse(text)
            .filter(|commands| !commands.is_empty())
            .map(Self::Script)
            .or_else(|| {
                let bytes = text.as_bytes();
                (bytes.len() <= crate::convert::MAX_SVG_BYTES
                    && crate::convert::looks_like_svg(bytes))
                .then(|| Self::Svg(bytes.to_vec()))
            })
    }
}

#[derive(Resource, Default)]
pub struct TextBuffer {
    pending: VecDeque<Command>,
    launch_source: Option<String>,
    playback_rate_index: usize,
    finish_work: Option<Motion>,
    #[cfg(feature = "doom")]
    pub(crate) open_doom: bool,
    #[cfg(any(test, not(target_arch = "wasm32")))]
    clipboard_read: Option<ClipboardRead>,
}

impl TextBuffer {
    pub fn clear(&mut self) {
        // An interrupted script may have reserved space for a million commands.
        self.pending = VecDeque::new();
        self.launch_source = None;
        self.finish_work = None;
        self.reset_playback_rate();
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
        #[cfg(target_arch = "wasm32")]
        crate::web_input::clear_paste();
    }

    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(crate) fn playing(&self, motion: &Motion) -> bool {
        motion.replaying() || motion.script_step() || (!motion.moving() && self.pending())
    }

    pub(crate) fn owns_movement(&self, motion: &Motion) -> bool {
        self.pending() || self.playing(motion) || self.finishing()
    }

    pub(crate) fn playback_rate(&self) -> u8 {
        PLAYBACK_RATES[self.playback_rate_index]
    }

    pub(crate) fn speed_up(&mut self) {
        self.playback_rate_index = (self.playback_rate_index + 1).min(PLAYBACK_RATES.len() - 1);
    }

    pub(crate) fn reset_playback_rate(&mut self) {
        self.playback_rate_index = 0;
    }

    pub(crate) fn speed_hint(&self, motion: &Motion, mode: MotionMode) -> Option<String> {
        (mode != MotionMode::None && self.playing(motion) && !self.finishing()).then(|| {
            if self.playback_rate_index == PLAYBACK_RATES.len() - 1 {
                "enter / finish".into()
            } else {
                format!("shift / speed {}", self.playback_rate())
            }
        })
    }

    pub(crate) fn finishing(&self) -> bool {
        self.finish_work.is_some()
    }

    pub(crate) fn begin_finish(&mut self, motion: Motion) {
        self.finish_work = Some(motion);
    }

    pub(crate) fn advance_finish(
        &mut self,
        motion: &mut Motion,
        mode: MotionMode,
        viewport: Vec2,
        bias: Vec2,
        focused: bool,
    ) {
        let Some(mut work) = self.finish_work.take() else {
            return;
        };
        // Use the normal playback path for ink and endpoints. Unlimited time
        // credit still yields after a bounded number of slices per frame.
        // Keep those slices private and silent until the whole drawing is ready.
        work.set_camera_bias(bias);
        let mut credit = f64::INFINITY;
        self.advance_playback(&mut work, &mut credit, false, mode, viewport, |_, _| false);
        motion.focused = focused;
        if self.playing(&work) {
            self.finish_work = Some(work);
        } else {
            work.focused = focused;
            *motion = work;
            self.reset_playback_rate();
        }
    }

    pub(crate) fn advance_fast(
        &mut self,
        motion: &mut Motion,
        dt: f32,
        focused: bool,
        mode: MotionMode,
        viewport: Vec2,
    ) -> bool {
        let arrival = if dt > STALL_SECONDS {
            // Preserve the native long-frame policy; web hidden time is handled
            // by the visibility clock instead.
            self.advance(motion, dt, focused, mode, viewport)
        } else {
            let mut credit = f64::from(dt) * f64::from(self.playback_rate());
            self.advance_playback(motion, &mut credit, focused, mode, viewport, |_, _| false)
        };
        if !self.playing(motion) {
            self.reset_playback_rate();
        }
        arrival
    }

    pub(crate) fn advance_playback(
        &mut self,
        motion: &mut Motion,
        credit: &mut f64,
        focused: bool,
        mode: MotionMode,
        viewport: Vec2,
        mut after_slice: impl FnMut(f64, &mut Motion) -> bool,
    ) -> bool {
        // Carry the scaled time across step boundaries, without entering the
        // live-input stall path or unboundedly executing zero-time commands.
        let mut arrival = false;
        for _ in 0..128 {
            if !self.playing(motion) || (*credit <= 0.0 && motion.moving()) {
                break;
            }
            let dt = motion.playback_slice(*credit as f32);
            arrival |= self.advance(motion, dt, focused, mode, viewport);
            let consumed = f64::from(dt).min(*credit);
            *credit -= consumed;
            if after_slice(consumed, motion) {
                break;
            }
        }
        arrival
    }

    fn clipboard_paste(&mut self, paste: ClipboardCommands) {
        if self.pending() || self.finishing() {
            return;
        }
        match paste {
            ClipboardCommands::Script(commands) => {
                self.pending = commands.into();
                self.reset_playback_rate();
            }
            ClipboardCommands::Svg(bytes) => {
                self.paste_image(crate::convert::clipboard_encoded(&bytes));
            }
            #[cfg(feature = "doom")]
            ClipboardCommands::Doom => self.open_doom = true,
        }
    }

    fn paste_image(&mut self, source: crate::convert::Result<String>) {
        match source {
            Ok(source) => self.paste(&source),
            Err(error) => warn!("Clipboard image could not be converted: {error}"),
        }
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn launch(&mut self, source: String) {
        if !self.pending() {
            self.paste(&source);
            if self.pending() {
                self.launch_source = Some(source);
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn has_launch_source(&self) -> bool {
        self.launch_source.is_some()
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn completed_launch(&mut self, motion: &Motion) -> Option<String> {
        if self.owns_movement(motion) || motion.moving() || motion.recording() {
            None
        } else {
            self.launch_source.take()
        }
    }

    pub fn paste(&mut self, text: &str) {
        // Never partially apply a valid prefix, nor overwrite in-flight input.
        if self.pending.is_empty()
            && !self.finishing()
            && let Some(commands) = command::parse(text)
        {
            self.pending = commands.into();
            self.reset_playback_rate();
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
            if self.pending.is_empty() {
                self.pending = VecDeque::new();
            }
            // Let the game's normal lifecycle inspect each live move or whole
            // batch endpoint before admitting another, even with motion=None.
            let was_recording = motion.recording();
            let cycle = matches!(command, Command::Cycle);
            let boundary =
                matches!(command, Command::Move(_) | Command::Vector(_)) && !was_recording;
            let input = command.input(motion);
            let arrival = motion.handle_input(input, 0.0, source, mode, viewport);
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
    fn read_image(&mut self) -> Option<image::RgbaImage> {
        None
    }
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

    #[cfg(all(not(target_arch = "wasm32"), any(unix, windows)))]
    fn read_image(&mut self) -> Option<image::RgbaImage> {
        // Bevy hands us packed RGBA8 pixels from the system clipboard.
        let image = self.fetch_image().ok()?;
        image::RgbaImage::from_raw(image.width(), image.height(), image.data?)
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
        && !buffer.finishing()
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
        if buffer.pending() || buffer.finishing() {
            return;
        }
        if let Some(paste) = result.as_deref().ok().and_then(ClipboardCommands::parse) {
            buffer.clipboard_paste(paste);
        } else if let Some(image) = clipboard.read_image() {
            buffer.paste_image(crate::convert::clipboard_rgba(image));
        }
    }
}

pub fn input(
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
    #[cfg(not(target_arch = "wasm32"))] motion: Res<Motion>,
    #[cfg(target_arch = "wasm32")] mut motion: ResMut<Motion>,
    mut buffer: ResMut<TextBuffer>,
    mut clipboard: ResMut<Clipboard>,
    capture: Res<Capture>,
    game: Res<Game>,
) {
    if !window.focused || capture.smoke || game.transitioning() {
        buffer.cancel_clipboard_read();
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
                buffer.cancel_clipboard_read();
                return;
            }
        }
        use crate::web_input::{self, Paste};
        if motion.replaying() || buffer.pending() || buffer.finishing() {
            web_input::clear_paste();
        } else {
            match web_input::take_paste() {
                Some(Paste::Text(paste)) => buffer.clipboard_paste(paste),
                Some(Paste::TextDrawing(source)) => {
                    motion.prepare_text_drawing();
                    buffer.launch(source);
                }
                Some(Paste::Image(bytes)) => {
                    buffer.paste_image(crate::convert::clipboard_encoded(&bytes));
                }
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_launch_preserves_source_but_does_not_replace_manual_history() {
        let view = Vec2::new(960.0, 640.0);
        let mut motion = Motion::default();
        let mut buffer = TextBuffer::default();
        for source in ["l j l k", "gkljhg"] {
            buffer.launch(source.to_owned());
            assert!(buffer.completed_launch(&motion).is_none());
            while buffer.owns_movement(&motion) || motion.moving() {
                buffer.advance(&mut motion, 0.016, true, MotionMode::Full, view);
            }
            motion.remember_launch(buffer.completed_launch(&motion).unwrap());
            assert_eq!(motion.last_move_text(), Some(source));
            assert!(buffer.completed_launch(&motion).is_none());
        }
        buffer.launch("hjkl".to_owned());
        buffer.advance(&mut motion, 0.0, true, MotionMode::None, view);
        buffer.clear();
        assert!(buffer.completed_launch(&motion).is_none());
        assert_eq!(motion.last_move_text(), Some("h"));
    }

    #[test]
    fn clear_releases_the_playback_queue() {
        let mut buffer = TextBuffer::default();
        buffer.paste(&"lh".repeat(1024));
        assert!(buffer.pending.capacity() >= 2048);

        buffer.clear();
        assert_eq!(buffer.pending.capacity(), 0);
    }

    #[test]
    fn last_move_releases_queue_without_disrupting_playback() {
        let mut buffer = TextBuffer::default();
        buffer.paste(&format!("{}l", "a".repeat(128)));
        let mut motion = Motion::default();
        let view = Vec2::new(960.0, 640.0);
        let capacity = buffer.pending.capacity();

        // The charge commands use the first update's entire command budget.
        buffer.advance(&mut motion, 0.0, true, MotionMode::None, view);
        assert_eq!(motion.moves(), 0);
        assert_eq!(buffer.pending.len(), 1);
        assert_eq!(buffer.pending.capacity(), capacity);

        buffer.advance(&mut motion, 0.0, true, MotionMode::None, view);
        assert_eq!(motion.moves(), 1);
        assert_eq!(buffer.pending.capacity(), 0);
    }
}
