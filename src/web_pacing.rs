//! Park the ordinary Canvas event loop between inputs and idle blinks.
use super::*;
use bevy::winit::{EventLoopProxyWrapper, UpdateMode, WinitUserEvent};
use std::{cell::OnceCell, time::Duration};
use winit::event_loop::EventLoopProxy;

thread_local! {
    static PROXY: OnceCell<EventLoopProxy<WinitUserEvent>> = const { OnceCell::new() };
}

pub(super) fn install_wake(proxy: Res<EventLoopProxyWrapper>) {
    PROXY.with(|slot| {
        let _ = slot.set((**proxy).clone());
    });
}

// Paste completion and menu admission are JS exports, not winit events.
pub(super) fn wake() {
    PROXY.with(|slot| {
        if let Some(proxy) = slot.get() {
            let _ = proxy.send_event(WinitUserEvent::WakeUp);
        }
    });
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pace {
    #[default]
    Continuous,
    SoundTail,
    Idle,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn schedule(
    mut settings: ResMut<WinitSettings>,
    game: Res<Game>,
    motion: Res<Motion>,
    prefs: Res<Preferences>,
    buffer: Res<buffer::TextBuffer>,
    chords: Res<DirectionChords>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    overlay: Option<Res<map_view::SheetOverlay>>,
    startup: Option<Res<web_start::StartupScript>>,
    voices: Query<(&Voice, Has<AudioSink>)>,
    time: Res<Time<Real>>,
    mut previous: Local<Pace>,
) {
    let idle = game.mode == Mode::Canvas
        && !game.transitioning()
        && !motion.needs_frames()
        && !buffer.owns_movement(&motion)
        && !chords.pending()
        && !chords.typed.queued()
        && keys.get_pressed().next().is_none()
        && mouse.get_pressed().next().is_none()
        && overlay.is_none()
        && startup.is_none()
        && time.elapsed_secs() >= 0.5;
    let mut pace = Pace::Continuous;
    let mut tail = sound::DURATION;
    if idle {
        pace = Pace::Idle;
        for (voice, has_sink) in &voices {
            let Some(wait) = voice.tail_wait(has_sink) else {
                pace = Pace::Continuous;
                break;
            };
            // Web Audio plays an established voice independently of the render loop.
            pace = Pace::SoundTail;
            tail = tail.min(wait);
        }
    }
    if pace == *previous {
        return;
    }
    *previous = pace;
    let mode = if pace != Pace::Continuous {
        // Set one deadline on entry. Replacing it every update would itself
        // force another redraw. Window and proxy events wake either mode.
        let blink = if prefs.motion.reduced() {
            Duration::from_secs(3600)
        } else {
            Duration::from_secs_f32(motion.next_blink())
        };
        UpdateMode::reactive_low_power(if pace == Pace::SoundTail {
            blink.min(Duration::from_secs_f32(tail))
        } else {
            blink
        })
    } else {
        UpdateMode::Continuous
    };
    settings.focused_mode = mode;
    settings.unfocused_mode = mode;
}
