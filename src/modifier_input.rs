//! Repair stale modifier releases from the window backend's aggregate flags.
//!
//! System UI such as the macOS Screenshot panel can swallow modifier key-up
//! without a focus change. Winit refreshes the flags on ordinary input, from
//! the OS on macOS and DOM events on the web. Bevy's ButtonInput tracks key
//! events, not those flags.
//! Use the last flags event of the frame AFTER InputSystems and BEFORE gameplay.
//! Never synthesize presses, reset gameplay keys, poll global input or add hooks.

use bevy::{
    input::{InputSystems, keyboard::Key},
    prelude::*,
    winit::RawWinitWindowEvent,
};
use winit::{event::WindowEvent, keyboard::ModifiersState};

pub fn plugin(app: &mut App) {
    app.add_systems(PreUpdate, reconcile_modifiers.after(InputSystems));
}

pub(super) fn reconcile_modifiers(
    mut events: MessageReader<RawWinitWindowEvent>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut logical: ResMut<ButtonInput<Key>>,
) {
    // ButtonInput has already consumed the entire frame's keyboard events.
    // Applying an earlier empty snapshot before a later active snapshot would
    // wrongly release a modifier that is actually held at the end of the frame.
    let latest = events
        .read()
        .filter_map(|event| {
            if let WindowEvent::ModifiersChanged(modifiers) = &event.event {
                Some(modifiers.state())
            } else {
                None
            }
        })
        .last();
    if let Some(modifiers) = latest {
        release_absent(&mut keys, &mut logical, modifiers);
    }
}

fn release_absent(
    keys: &mut ButtonInput<KeyCode>,
    logical: &mut ButtonInput<Key>,
    modifiers: ModifiersState,
) {
    for (pair, key, down) in [
        (
            [KeyCode::SuperLeft, KeyCode::SuperRight],
            Key::Super,
            modifiers.super_key(),
        ),
        (
            [KeyCode::ControlLeft, KeyCode::ControlRight],
            Key::Control,
            modifiers.control_key(),
        ),
        (
            [KeyCode::ShiftLeft, KeyCode::ShiftRight],
            Key::Shift,
            modifiers.shift_key(),
        ),
        (
            [KeyCode::AltLeft, KeyCode::AltRight],
            Key::Alt,
            modifiers.alt_key(),
        ),
    ] {
        if !down {
            logical.release(key);
            for key in pair {
                keys.release(key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Preferences,
        buffer::{self, ClipboardText, TextBuffer},
        motion::{Direction, Motion, MotionMode},
        tests::advance,
    };
    use bevy::input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput},
    };
    use winit::window::WindowId;

    fn app(bridge: bool) -> App {
        let mut app = crate::tests::input_app();
        app.add_plugins(InputPlugin)
            .add_message::<RawWinitWindowEvent>();
        if bridge {
            plugin(&mut app);
        }
        app
    }

    fn native(app: &mut App, state: ModifiersState) {
        app.world_mut().write_message(RawWinitWindowEvent {
            window_id: WindowId::from(1),
            event: WindowEvent::ModifiersChanged(state.into()),
        });
    }

    fn key(app: &mut App, code: KeyCode, state: ButtonState) {
        let mut window = app
            .world_mut()
            .query_filtered::<Entity, With<bevy::window::PrimaryWindow>>();
        let window = window.single(app.world()).unwrap();
        let logical_key = match code {
            KeyCode::SuperLeft | KeyCode::SuperRight => Key::Super,
            KeyCode::ControlLeft | KeyCode::ControlRight => Key::Control,
            KeyCode::ShiftLeft | KeyCode::ShiftRight => Key::Shift,
            KeyCode::AltLeft | KeyCode::AltRight => Key::Alt,
            KeyCode::KeyH => Key::Character("h".into()),
            KeyCode::KeyC => Key::Character("c".into()),
            KeyCode::KeyV => Key::Character("v".into()),
            _ => panic!("unsupported test key"),
        };
        app.world_mut().write_message(KeyboardInput {
            key_code: code,
            logical_key,
            state,
            text: None,
            repeat: false,
            window,
        });
    }

    #[test]
    fn screenshot_modifier_gap_recovers_on_the_same_fresh_key_press() {
        for bridge in [false, true] {
            for modifier in [
                KeyCode::SuperLeft,
                KeyCode::SuperRight,
                KeyCode::ControlLeft,
                KeyCode::ControlRight,
            ] {
                let mut app = app(bridge);
                key(&mut app, modifier, ButtonState::Pressed);
                native(
                    &mut app,
                    if matches!(modifier, KeyCode::SuperLeft | KeyCode::SuperRight) {
                        ModifiersState::SUPER
                    } else {
                        ModifiersState::CONTROL
                    },
                );
                advance(&mut app, 0.0);
                // No focus change and NO modifier key-up: exactly the cache gap.
                native(&mut app, ModifiersState::empty());
                key(&mut app, KeyCode::KeyH, ButtonState::Pressed);
                advance(&mut app, 0.0);
                let keys = app.world().resource::<ButtonInput<KeyCode>>();
                assert!(keys.pressed(KeyCode::KeyH), "the key still highlights");
                assert_eq!(keys.pressed(modifier), !bridge);
                let logical = if matches!(modifier, KeyCode::SuperLeft | KeyCode::SuperRight) {
                    Key::Super
                } else {
                    Key::Control
                };
                assert_eq!(
                    app.world().resource::<ButtonInput<Key>>().pressed(logical),
                    !bridge
                );
                advance(&mut app, crate::input::CHORD_SECONDS);
                assert_eq!(app.world().resource::<Motion>().moves(), u64::from(bridge));
            }
        }
    }

    #[test]
    fn final_native_snapshot_preserves_real_holds_and_never_invents_modifier_presses() {
        let mut app = app(true);
        for code in [
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
            KeyCode::ShiftLeft,
            KeyCode::ShiftRight,
        ] {
            key(&mut app, code, ButtonState::Pressed);
        }
        native(&mut app, ModifiersState::empty());
        native(&mut app, ModifiersState::SUPER | ModifiersState::SHIFT);
        advance(&mut app, 0.0);
        let keys = app.world().resource::<ButtonInput<KeyCode>>();
        assert!(keys.pressed(KeyCode::SuperLeft) && keys.pressed(KeyCode::SuperRight));
        assert!(keys.pressed(KeyCode::ShiftLeft) && keys.pressed(KeyCode::ShiftRight));
        native(&mut app, ModifiersState::CONTROL | ModifiersState::ALT);
        advance(&mut app, 0.0);
        let keys = app.world().resource::<ButtonInput<KeyCode>>();
        assert!(!buffer::modified(keys));
        assert!(!keys.pressed(KeyCode::ShiftLeft) && !keys.pressed(KeyCode::ShiftRight));
        assert!(!keys.pressed(KeyCode::ControlLeft) && !keys.pressed(KeyCode::AltLeft));
    }

    #[derive(Resource, Default)]
    struct Clipboard {
        writes: Vec<String>,
        reads: usize,
    }
    impl ClipboardText for Clipboard {
        fn read_text(&mut self) -> bevy::clipboard::ClipboardRead {
            self.reads += 1;
            bevy::clipboard::ClipboardRead::Ready(Ok("j".into()))
        }
        fn write_text(&mut self, text: &str) {
            self.writes.push(text.into());
        }
    }
    fn shortcuts(
        keys: Res<ButtonInput<KeyCode>>,
        motion: Res<Motion>,
        mut buffer: ResMut<TextBuffer>,
        mut clipboard: ResMut<Clipboard>,
    ) {
        buffer::shortcuts(&keys, &motion, &mut buffer, &mut *clipboard);
    }

    #[test]
    fn legitimate_command_and_control_copy_paste_keep_working_with_native_reconciliation() {
        for (code, state) in [
            (KeyCode::SuperLeft, ModifiersState::SUPER),
            (KeyCode::ControlRight, ModifiersState::CONTROL),
        ] {
            let mut app = app(true);
            app.init_resource::<Clipboard>()
                .add_systems(Update, shortcuts.before(crate::drive));
            app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
            app.world_mut().resource_mut::<Motion>().tick_mode(
                0.0,
                &[Direction::Right],
                [false; 4],
                true,
                MotionMode::None,
                Vec2::splat(1000.0),
            );
            key(&mut app, code, ButtonState::Pressed);
            native(&mut app, state);
            key(&mut app, KeyCode::KeyC, ButtonState::Pressed);
            advance(&mut app, 0.0);
            assert_eq!(app.world().resource::<Clipboard>().writes, ["l"]);
            assert_eq!(app.world().resource::<Motion>().moves(), 1);
            key(&mut app, KeyCode::KeyC, ButtonState::Released);
            key(&mut app, KeyCode::KeyV, ButtonState::Pressed);
            native(&mut app, state);
            advance(&mut app, 0.0);
            assert_eq!(app.world().resource::<Clipboard>().reads, 1);
            assert_eq!(app.world().resource::<Motion>().cell, [1, -1]);
            assert_eq!(app.world().resource::<Motion>().moves(), 2);
        }
    }
}
