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
    voices: Query<(), With<Voice>>,
    time: Res<Time<Real>>,
) {
    let idle = game.mode == Mode::Canvas
        && !game.transitioning()
        && !motion.needs_frames()
        && !buffer.pending()
        && !chords.pending()
        && keys.get_pressed().next().is_none()
        && mouse.get_pressed().next().is_none()
        && overlay.is_none()
        && startup.is_none()
        && voices.is_empty()
        && time.elapsed_secs() >= 0.5;
    if idle == (settings.focused_mode != UpdateMode::Continuous) {
        return;
    }
    let mode = if idle {
        // Set one deadline on entry. Replacing it every update would itself
        // force another redraw. Window and proxy events wake either mode.
        UpdateMode::reactive_low_power(if prefs.motion.reduced() {
            Duration::from_secs(3600)
        } else {
            Duration::from_secs_f32(motion.next_blink())
        })
    } else {
        UpdateMode::Continuous
    };
    settings.focused_mode = mode;
    settings.unfocused_mode = mode;
}
