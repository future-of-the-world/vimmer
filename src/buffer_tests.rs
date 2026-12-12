//! Normal regressions use a memory transport; only the opt-in native test touches the OS clipboard.

use super::*;
use crate::{
    buffer::{ClipboardText, TextBuffer},
    tests::{
        advance, finish_recording, input_app, mission_app, mode_app, start_recording, tap,
        window_mut,
    },
};

#[derive(Resource, Default)]
struct MemoryClipboard {
    text: String,
    writes: usize,
    reads: usize,
    image: Option<image::RgbaImage>,
}

impl ClipboardText for MemoryClipboard {
    fn read_text(&mut self) -> bevy::clipboard::ClipboardRead {
        self.reads += 1;
        bevy::clipboard::ClipboardRead::Ready(Ok(self.text.clone()))
    }

    fn read_image(&mut self) -> Option<image::RgbaImage> {
        self.image.take()
    }

    fn write_text(&mut self, text: &str) {
        self.writes += 1;
        self.text = text.to_owned();
    }
}

fn clipboard_input(
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
    motion: Res<Motion>,
    mut buffer: ResMut<TextBuffer>,
    mut clipboard: ResMut<MemoryClipboard>,
    game: Option<Res<Game>>,
) {
    if window.focused && !game.is_some_and(|game| game.transitioning()) {
        buffer::shortcuts(&keys, &motion, &mut buffer, &mut *clipboard);
    }
}

pub(super) fn with_clipboard(mut app: App) -> App {
    app.init_resource::<MemoryClipboard>().add_systems(
        Update,
        clipboard_input
            .in_set(CanvasSystems::Clipboard)
            .before(drive),
    );
    app
}

fn app(mode: MotionMode) -> App {
    let mut app = with_clipboard(input_app());
    app.world_mut().resource_mut::<Preferences>().motion = mode;
    app
}

pub(super) fn paste(app: &mut App, text: &str) {
    app.world_mut().resource_mut::<MemoryClipboard>().text = text.to_owned();
    tap(app, &[KeyCode::SuperLeft, KeyCode::KeyV]);
}

fn settle(app: &mut App) {
    for _ in 0..5000 {
        let motion = app.world().resource::<Motion>();
        if !app.world().resource::<TextBuffer>().pending()
            && !motion.moving()
            && !motion.replaying()
        {
            return;
        }
        advance(app, motion::STEP_SECONDS);
    }
    panic!("pasted input did not settle");
}

fn clear_canvas_with_delete(app: &mut App) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Delete);
    advance(app, 0.0);
    for _ in 0..4 {
        advance(app, 0.25);
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Delete);
    advance(app, 0.0);
}

#[test]
fn blank_canvas_inkless_travel_omits_only_the_first_departure_dot() {
    for cleared in [false, true] {
        for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
            let mut app = with_clipboard(mode_app(Mode::Canvas));
            app.world_mut().resource_mut::<Preferences>().motion = mode;
            if cleared {
                clear_canvas_with_delete(&mut app);
            }
            let marks = |app: &App| {
                app.world()
                    .resource::<Motion>()
                    .ink
                    .segments([0, 0], [-2, 2, -2, 2])
            };
            assert!(marks(&app).is_empty(), "{mode:?}, cleared={cleared}");
            tap(&mut app, &[KeyCode::Quote]);
            tap(&mut app, &[KeyCode::KeyL]);
            settle(&mut app);
            assert_eq!(
                marks(&app),
                [(Vec2::X, Vec2::X)],
                "{mode:?}, cleared={cleared}"
            );
            paste(&mut app, "'h");
            settle(&mut app);
            assert!(
                marks(&app).contains(&(Vec2::ZERO, Vec2::ZERO)),
                "{mode:?}, cleared={cleared}"
            );
        }
    }
}

#[test]
fn pasting_converted_vimmy_on_a_blank_canvas_does_not_restamp_the_origin() {
    let source =
        crate::convert::render(include_bytes!("../assets/vimmy.svg"), Default::default()).unwrap();
    for cleared in [false, true] {
        let mut app = with_clipboard(mode_app(Mode::Canvas));
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
        if cleared {
            clear_canvas_with_delete(&mut app);
        }
        paste(&mut app, &source);
        settle(&mut app);
        let ink = app
            .world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-100, 100, -100, 100]);
        assert!(ink.iter().any(|(a, b)| a != b), "cleared={cleared}");
        assert!(
            !ink.contains(&(Vec2::ZERO, Vec2::ZERO)),
            "cleared={cleared}"
        );
    }
}

#[test]
fn image_paste_replays_the_converted_script_and_valid_text_takes_priority() {
    let image = image::RgbaImage::from_fn(360, 1, |x, _| {
        image::Rgba([0, 0, 0, if (180..190).contains(&x) { 255 } else { 0 }])
    });
    let script = crate::convert::clipboard_rgba(image.clone()).unwrap();
    let mut pasted_image = app(MotionMode::None);
    pasted_image
        .world_mut()
        .resource_mut::<MemoryClipboard>()
        .image = Some(image.clone());
    paste(&mut pasted_image, "https://example.com/clipboard-image.png");
    settle(&mut pasted_image);

    let mut pasted_script = app(MotionMode::None);
    pasted_script
        .world_mut()
        .resource_mut::<MemoryClipboard>()
        .image = Some(image);
    paste(&mut pasted_script, &script);
    settle(&mut pasted_script);
    assert!(
        pasted_script
            .world()
            .resource::<MemoryClipboard>()
            .image
            .is_some()
    );
    for app in [&pasted_image, &pasted_script] {
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [5, 0]);
        assert_eq!(motion.last_move_text(), Some("sal"));
        assert!(!motion.ink.segments([0, 0], [-10, 10, -10, 10]).is_empty());
    }
    let ink = |app: &App| {
        app.world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-10, 10, -10, 10])
    };
    assert_eq!(ink(&pasted_image), ink(&pasted_script));

    let mut pasted_svg = app(MotionMode::None);
    paste(
        &mut pasted_svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="360" height="1"><rect x="180" width="10" height="1"/></svg>"#,
    );
    settle(&mut pasted_svg);
    assert_eq!(pasted_svg.world().resource::<Motion>().cell, [5, 0]);
    assert_eq!(ink(&pasted_svg), ink(&pasted_image));
}

#[test]
fn command_and_control_copy_only_write_text_and_paste_repeats_one_move() {
    for modifier in [
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ] {
        for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
            let mut app = app(mode);
            app.world_mut().resource_mut::<MemoryClipboard>().text = "keep".into();
            tap(&mut app, &[modifier, KeyCode::KeyC]);
            assert_eq!(app.world().resource::<MemoryClipboard>().text, "keep");
            assert_eq!(app.world().resource::<MemoryClipboard>().writes, 0);
            tap(&mut app, &[KeyCode::KeyJ]);
            settle(&mut app);
            tap(&mut app, &[modifier, KeyCode::KeyC]);
            let clipboard = app.world().resource::<MemoryClipboard>();
            assert_eq!(clipboard.text, "j");
            assert_eq!(clipboard.writes, 1);
            let motion = app.world().resource::<Motion>();
            assert_eq!(motion.cell, [0, -1]);
            assert_eq!(motion.moves(), 1);
            tap(&mut app, &[modifier, KeyCode::KeyV]);
            settle(&mut app);
            assert_eq!(app.world().resource::<Motion>().cell, [0, -2]);
            assert_eq!(app.world().resource::<Motion>().moves(), 2);
        }
    }
}

#[cfg(not(feature = "doom"))]
#[test]
fn without_the_plugin_doom_is_ordinary_invalid_command_text() {
    let mut app = with_clipboard(mode_app(Mode::Canvas));
    paste(&mut app, "doom");
    let motion = app.world().resource::<Motion>();
    assert_eq!(motion.moves(), 0);
    assert!(!motion.recording());
    assert!(!app.world().resource::<TextBuffer>().pending());
    paste(&mut app, "j");
    settle(&mut app);
    assert_eq!(app.world().resource::<Motion>().cell, [0, -1]);
}

#[test]
fn copying_during_recording_preserves_charge_and_recording() {
    let mut app = app(MotionMode::None);
    tap(&mut app, &[KeyCode::KeyJ]);
    start_recording(&mut app);
    tap(&mut app, &[KeyCode::KeyL]);
    for modifier in [KeyCode::SuperLeft, KeyCode::ControlLeft] {
        tap(&mut app, &[modifier, KeyCode::KeyC]);
        let motion = app.world().resource::<Motion>();
        assert!(motion.recording());
        assert_eq!(motion.distance_label(), "1");
        assert_eq!(motion.hold_label(), "g / recorded 1");
        assert_eq!(app.world().resource::<MemoryClipboard>().text, "j");
    }
    finish_recording(&mut app);
    assert_eq!(app.world().resource::<Motion>().cell, [1, -1]);
    assert_eq!(app.world().resource::<Motion>().moves(), 2);
}

#[test]
fn shortcuts_are_edge_only_and_ignored_without_focus() {
    let mut app = app(MotionMode::None);
    tap(&mut app, &[KeyCode::KeyJ]);
    {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::ControlLeft);
        keys.press(KeyCode::KeyC);
    }
    for _ in 0..5 {
        advance(&mut app, 0.1);
    }
    assert_eq!(app.world().resource::<MemoryClipboard>().writes, 1);
    {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(KeyCode::KeyC);
        keys.press(KeyCode::KeyV);
    }
    for _ in 0..5 {
        advance(&mut app, 0.1);
    }
    assert_eq!(app.world().resource::<MemoryClipboard>().reads, 1);
    assert_eq!(app.world().resource::<Motion>().moves(), 2);
    {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(KeyCode::KeyV);
        keys.release(KeyCode::ControlLeft);
    }
    advance(&mut app, 0.0);
    window_mut(&mut app).focused = false;
    tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyV]);
    assert_eq!(app.world().resource::<MemoryClipboard>().reads, 1);
    assert_eq!(app.world().resource::<Motion>().moves(), 2);
}

#[test]
fn valid_text_can_extend_a_physical_recording_without_implicitly_stopping_it() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode);
        start_recording(&mut app);
        tap(&mut app, &[KeyCode::KeyF]);
        paste(&mut app, "j ;kl;");
        let motion = app.world().resource::<Motion>();
        assert!(motion.recording());
        assert_eq!(motion.hold_label(), "g / recorded 2");
        assert_eq!(motion.moves(), 0);
        assert_eq!(motion.distance_label(), "1");
        finish_recording(&mut app);
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(
            motion.exact_position(),
            crate::world::Position::default().advance([2, 1])
        );
        assert_eq!(motion.moves(), 1);
        assert_eq!(motion.last_move_text(), Some("gfj;kl;g"));
    }
}

#[test]
fn invalid_text_never_executes_a_valid_prefix_or_changes_recording_and_counter() {
    let mut app = app(MotionMode::None);
    tap(&mut app, &[KeyCode::KeyD]);
    for text in [
        "j!",
        "gdudjdhdkdlgx",
        "j\u{a0}",
        "gj;kl",
        "jf;fkl;",
        "gjl)g",
        "j\u{b}",
        "J",
        " \t\r\n",
    ] {
        paste(&mut app, text);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [0, 0], "{text:?}");
        assert_eq!(motion.moves(), 0);
        assert_eq!(motion.cycle_repeats(), 6);
        assert!(!motion.recording());
        assert!(!app.world().resource::<TextBuffer>().pending());
    }
    start_recording(&mut app);
    tap(&mut app, &[KeyCode::KeyD]);
    paste(&mut app, "lfx");
    let motion = app.world().resource::<Motion>();
    assert!(motion.recording());
    assert_eq!(motion.hold_label(), "g / recording");
    assert_eq!(motion.distance_label(), "6");
}

#[test]
fn example_draws_six_six_cell_squares_and_copy_keeps_the_entire_batch() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode);
        // One update is enough to admit the complete recorded program.
        app.world_mut()
            .resource_mut::<TextBuffer>()
            .paste(" d\n g\t d j\r d h d k d l g ");
        advance(&mut app, 0.0);
        let motion = app.world().resource::<Motion>();
        if mode != MotionMode::None {
            assert_eq!(motion.hold_label(), "g / playing 24");
        }
        assert_eq!(motion.last_move_text(), Some("dgdjdhdkdlg"));
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [0, 0]);
        assert_eq!(motion.moves(), 1);
        let ink = motion.ink.segments([0, 0], [-7, 1, -7, 1]);
        assert_eq!(ink.iter().filter(|(a, b)| a != b).count(), 24);
        tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyC]);
        assert_eq!(
            app.world().resource::<MemoryClipboard>().text,
            "dgdjdhdkdlg"
        );
        tap(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyV]);
        settle(&mut app);
        assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 2);
    }
}

#[test]
fn physical_diagonal_copies_as_one_group_while_ungrouped_text_is_sequential() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode);
        tap(&mut app, &[KeyCode::KeyK, KeyCode::KeyL]);
        settle(&mut app);
        tap(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyC]);
        assert_eq!(app.world().resource::<MemoryClipboard>().text, ";kl;");
        tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyV]);
        settle(&mut app);
        assert_eq!(app.world().resource::<Motion>().cell, [2, 2]);
        assert_eq!(app.world().resource::<Motion>().moves(), 2);
        paste(&mut app, "kl");
        settle(&mut app);
        assert_eq!(app.world().resource::<Motion>().cell, [3, 3]);
        assert_eq!(app.world().resource::<Motion>().moves(), 4);
    }
}

#[test]
fn vectors_copy_and_replay_as_single_steps() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode);
        paste(&mut app, ";fhak;");
        settle(&mut app);
        let before = app.world().resource::<Motion>().exact_position();
        assert_eq!(before, crate::world::Position::default().advance([-1, 4]));
        tap(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyC]);
        tap(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyV]);
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [-1, 4]);
        assert_eq!(motion.moves(), 2);
    }
}

#[test]
fn copied_nested_half_distance_batches_round_trip_in_all_motion_modes() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode);
        // Outer 2x, inner 2x, with a 1.5-cell diagonal and a half-left suffix.
        paste(&mut app, "gagagaf;kl;gjgfhg");
        settle(&mut app);
        let before = app.world().resource::<Motion>().exact_position();
        tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyC]);
        let text = app.world().resource::<MemoryClipboard>().text.clone();
        assert_eq!(text, "gagagaf;kl;gjgfhg");
        tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyV]);
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.exact_position(), before.advance([11, 8]));
        assert_eq!(motion.moves(), 2);
    }
}

#[test]
fn charged_and_blocked_moves_copy_the_admitted_command_not_only_the_clipped_travel() {
    let mut app = app(MotionMode::None);
    app.insert_resource(Motion::new(Terrain::fixed([[0, 0], [1, 0]])));
    tap(&mut app, &[KeyCode::KeyD]);
    tap(&mut app, &[KeyCode::KeyL]);
    tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyC]);
    assert_eq!(app.world().resource::<MemoryClipboard>().text, "dl");
    assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
    tap(&mut app, &[KeyCode::KeyK]); // Fully blocked: keep the last actual move.
    assert_eq!(
        app.world().resource::<Motion>().last_move_text(),
        Some("dl")
    );
    app.world_mut()
        .resource_mut::<Motion>()
        .reset(Terrain::empty(), None, None);
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyV]);
    settle(&mut app);
    assert_eq!(app.world().resource::<Motion>().cell, [6, 0]);
    assert_eq!(app.world().resource::<Motion>().moves(), 1);
}

#[test]
fn pasted_paths_use_exact_obstacle_checks_and_final_only_mission_matching() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = with_clipboard(mission_app(Terrain::empty(), [1, 0], false));
        app.world_mut().resource_mut::<Preferences>().motion = mode;
        paste(&mut app, "gllg");
        settle(&mut app);
        assert_eq!(app.world().resource::<Motion>().cell, [2, 0]);
        assert_eq!(app.world().resource::<Mission>().completed, 0);
        paste(&mut app, "h");
        settle(&mut app);
        assert_eq!(app.world().resource::<Mission>().completed, 1);

        let mut app = app_with_floor(mode);
        paste(&mut app, "gd;kl;g");
        settle(&mut app);
        // The first diagonal slides at the blocked upper neighbor; no corner cut.
        assert_eq!(app.world().resource::<Motion>().cell, [2, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
    }
}

fn app_with_floor(mode: MotionMode) -> App {
    let mut app = app(mode);
    app.insert_resource(Motion::new(Terrain::fixed([[0, 0], [1, 0], [2, 0]])));
    app
}

#[test]
fn level_success_retry_and_hub_selection_discard_the_rest_of_pasted_text() {
    for text in ["sll", "lll"] {
        let mut app = with_clipboard(mode_app(Mode::Level(0)));
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
        paste(&mut app, text);
        assert!(app.world().resource::<Game>().transitioning());
        assert!(!app.world().resource::<TextBuffer>().pending());
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
        let last = app
            .world()
            .resource::<Motion>()
            .last_move_text()
            .unwrap()
            .to_owned();
        for _ in 0..10 {
            advance(&mut app, 0.1);
        }
        assert_eq!(app.world().resource::<Motion>().moves(), 0);
        assert_eq!(
            app.world().resource::<Motion>().last_move_text(),
            Some(last.as_str())
        );
    }
    let mut app = with_clipboard(mode_app(Mode::Hub));
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    paste(&mut app, "alljj");
    assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));
    assert_eq!(app.world().resource::<Motion>().moves(), 0);
    assert!(!app.world().resource::<TextBuffer>().pending());
}

#[test]
fn focus_loss_finishes_queued_text_and_c_interrupts_private_none_playback() {
    let mut app = app(MotionMode::None);
    app.world_mut().resource_mut::<TextBuffer>().paste("jkl");
    advance(&mut app, 0.0);
    assert_eq!(app.world().resource::<Motion>().cell, [0, -1]);
    window_mut(&mut app).focused = false;
    advance(&mut app, 0.0);
    assert!(app.world().resource::<TextBuffer>().pending());
    assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
    window_mut(&mut app).focused = true;
    advance(&mut app, 0.0);
    assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);

    let program = format!("g{}g{}glhgggj", "d".repeat(200), "d".repeat(200));
    app.world_mut().resource_mut::<TextBuffer>().paste(&program);
    for _ in 0..5 {
        advance(&mut app, 0.0);
    }
    let motion = app.world().resource::<Motion>();
    assert!(motion.replaying());
    assert_eq!(motion.cell, [1, 0]);
    assert_eq!(motion.moves(), 3); // Private None work has not published its count.
    assert!(motion.last_move_text().unwrap().starts_with('g'));
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyC]);
    assert!(app.world().resource::<Motion>().replaying()); // Copy is not C.
    tap(&mut app, &[KeyCode::KeyC]);
    assert!(!app.world().resource::<Motion>().replaying());
    assert!(!app.world().resource::<TextBuffer>().pending());
    advance(&mut app, 0.1);
    assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
}

#[test]
fn accepted_fullmap_paste_draws_identically_while_unfocused_without_live_input() {
    fn draw(lose_focus: bool, mode: MotionMode) -> (world::Position, u64, Vec<(Vec2, Vec2)>) {
        let mut app = with_clipboard(mode_app(Mode::Canvas));
        app.world_mut().resource_mut::<Preferences>().motion = mode;
        app.world_mut().resource_mut::<Preferences>().minimap_size = 3;
        advance(&mut app, 0.0); // Reconcile the fresh scene before the opening key edge.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Equal);
        for _ in 0..12 {
            advance(&mut app, 0.1);
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Equal);
        advance(&mut app, 0.0);
        assert!(app.world().resource::<map_view::MapState>().active);
        // More than three dispatch budgets: focus changes inside a still-open paste cycle.
        paste(&mut app, &format!("g{}l;kl;hg'kfj", "f".repeat(600)));
        assert!(app.world().resource::<Motion>().recording());
        if lose_focus {
            window_mut(&mut app).focused = false;
            tap(&mut app, &[KeyCode::KeyC, KeyCode::KeyH]);
            paste(&mut app, "ssssj"); // Not a second clipboard read.
        }
        if lose_focus {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyL);
            advance(&mut app, 0.0); // Deliver the press while unfocused, even if playback just finished.
        }
        settle(&mut app);
        assert_eq!(app.world().resource::<MemoryClipboard>().reads, 1);
        assert_eq!(app.world().resource::<Motion>().focused, !lose_focus);
        if lose_focus {
            assert!(!app.world().resource::<Arrival>().0);
        }
        window_mut(&mut app).focused = true;
        // A key held across refocus cannot restart or append to the completed paste.
        for _ in 0..12 {
            advance(&mut app, 0.1);
        }
        assert!(app.world().resource::<map_view::MapState>().active);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.moves(), 3);
        (
            motion.exact_position(),
            motion.moves(),
            motion.ink.segments([0, 0], [-10, 10, -10, 10]),
        )
    }
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        assert_eq!(draw(true, mode), draw(false, mode));
    }
}

#[test]
fn long_recording_input_is_bounded_per_frame_and_survives_focus_loss() {
    let mut app = app(MotionMode::None);
    app.world_mut()
        .resource_mut::<TextBuffer>()
        .paste(&format!("g{}lg", "a".repeat(10_000)));
    advance(&mut app, 0.0);
    assert!(app.world().resource::<TextBuffer>().pending());
    assert!(app.world().resource::<Motion>().recording());
    assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 128);
    window_mut(&mut app).focused = false;
    advance(&mut app, 0.0);
    assert!(app.world().resource::<TextBuffer>().pending());
    assert!(app.world().resource::<Motion>().recording());
    settle(&mut app);
    assert_eq!(app.world().resource::<Motion>().cell, [999, 0]);
}

#[test]
fn f_live_subtracts_half_from_the_next_move_without_interrupting() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode);
        tap(&mut app, &[KeyCode::KeyD]);
        tap(&mut app, &[KeyCode::KeyF]);
        assert_eq!(app.world().resource::<Motion>().distance_label(), "5.5");
        assert!(!app.world().resource::<Motion>().recording());
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        advance(&mut app, input::CHORD_SECONDS);
        advance(&mut app, input::CHORD_SECONDS);
        let motion = app.world().resource::<Motion>();
        let before = motion.exact_position();
        let moving = motion.moving();
        assert_eq!(motion.moves(), 1);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyF);
        advance(&mut app, 0.0);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.exact_position(), before);
        assert_eq!(motion.moving(), moving);
        assert!(!motion.recording());
        assert_eq!(motion.distance_label(), "0.5");
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release_all();
        advance(&mut app, 0.0);
        settle(&mut app);
        assert_eq!(
            app.world()
                .resource::<Motion>()
                .exact_position()
                .axis_label(0),
            "5.5"
        );
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
    }
}

#[test]
fn live_half_moves_copy_without_a_recording_wrapper_and_paste_exactly() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        for (key, text, halves) in [
            (KeyCode::KeyH, "fh", [-1, 0]),
            (KeyCode::KeyJ, "fj", [0, -1]),
            (KeyCode::KeyK, "fk", [0, 1]),
            (KeyCode::KeyL, "fl", [1, 0]),
        ] {
            let mut app = with_clipboard(mission_app(Terrain::empty(), halves, false));
            app.world_mut().resource_mut::<Preferences>().motion = mode;
            tap(&mut app, &[KeyCode::KeyF, key]);
            settle(&mut app);
            let motion = app.world().resource::<Motion>();
            assert_eq!(
                motion.exact_position(),
                crate::world::Position::default().advance(halves)
            );
            assert_eq!(motion.distance_label(), "1");
            assert_eq!(motion.moves(), 1);
            assert!(!motion.recording());
            assert_eq!(app.world().resource::<Mission>().completed, 0);
            tap(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyC]);
            assert_eq!(app.world().resource::<MemoryClipboard>().text, text);
            tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyV]);
            settle(&mut app);
            let motion = app.world().resource::<Motion>();
            assert_eq!(
                motion.exact_position(),
                crate::world::Position::default().advance(halves.map(|n| n * 2))
            );
            assert_eq!(motion.moves(), 2);
            assert_eq!(motion.distance_label(), "1");
            assert!(!motion.recording());
            assert_eq!(app.world().resource::<Mission>().completed, 1);
        }
    }
}

#[test]
fn minus_half_is_edge_only_and_adds_to_a_fractional_charge() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode);
        tap(&mut app, &[KeyCode::KeyA]);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyF);
        for _ in 0..3 {
            advance(&mut app, 0.1);
            assert_eq!(app.world().resource::<Motion>().distance_label(), "1.5");
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyF);
        advance(&mut app, 0.0);
        for expected in ["1", "0.5", "0.5"] {
            tap(&mut app, &[KeyCode::KeyF]);
            assert_eq!(app.world().resource::<Motion>().distance_label(), expected);
        }
        tap(&mut app, &[KeyCode::KeyA]);
        assert_eq!(app.world().resource::<Motion>().distance_label(), "1.5");
        tap(&mut app, &[KeyCode::KeyL]);
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.exact_position().axis_label(0), "1.5");
        assert_eq!(motion.moves(), 1);
        assert_eq!(motion.distance_label(), "1");
        assert_eq!(motion.last_move_text(), Some("afl"));
    }
}

#[test]
fn minus_half_hint_is_clickable_beside_asd_and_respects_hiding_and_focus() {
    for size in [
        Vec2::new(440.0, 320.0),
        Vec2::new(760.0, 640.0),
        Vec2::new(960.0, 640.0),
        Vec2::new(2560.0, 1440.0),
    ] {
        let mut app = app(MotionMode::None);
        window_mut(&mut app).resolution.set(size.x, size.y);
        app.add_systems(Update, hud::apply_visibility.after(drive));
        let hint = app
            .world_mut()
            .spawn((SceneNode::MinusHalfLabel, Visibility::Inherited))
            .id();
        let p = scene::minus_half_position(size) + Vec2::X * 20.0 * scene::ui_scale(size);
        let cursor = Vec2::new(p.x + size.x * 0.5, size.y * 0.5 - p.y);
        assert_eq!(hit_at(cursor, size), Some(Hit::MinusHalf));
        assert_eq!(
            scene::minus_half_position(size).y,
            speed_key_position(0, size).y
        );
        tap(&mut app, &[KeyCode::KeyA]);
        window_mut(&mut app).set_cursor_position(Some(cursor));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        for _ in 0..3 {
            advance(&mut app, 0.0);
            assert_eq!(app.world().resource::<Motion>().distance_label(), "1.5");
            assert_eq!(
                app.world().get::<Visibility>(hint),
                Some(&Visibility::Inherited)
            );
        }
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::Tab]);
        assert_eq!(
            app.world().get::<Visibility>(hint),
            Some(&Visibility::Hidden)
        );
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        advance(&mut app, 0.0);
        assert_eq!(app.world().resource::<Motion>().distance_label(), "1.5");
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::KeyF]); // Hidden controls still accept keyboard input.
        assert_eq!(app.world().resource::<Motion>().distance_label(), "1");
        window_mut(&mut app).focused = false;
        tap(&mut app, &[KeyCode::KeyF]);
        assert_eq!(app.world().resource::<Motion>().distance_label(), "1");
        assert_eq!(app.world().resource::<Motion>().moves(), 0);
        assert!(!app.world().resource::<Motion>().recording());
    }
}

#[test]
fn minus_half_key_uses_asd_styling_and_has_a_stable_label() {
    for size in [Vec2::new(440.0, 320.0), Vec2::new(960.0, 640.0)] {
        for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
            let mut app = app(mode);
            window_mut(&mut app).resolution.set(size.x, size.y);
            app.init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<ColorMaterial>>()
                .init_resource::<Assets<AudioSource>>()
                .init_resource::<Assets<Font>>()
                .insert_resource(Mission::fixed([99, 99]))
                .add_systems(Startup, setup)
                .add_systems(Update, (paint, hud::apply_visibility).chain().after(drive));
            advance(&mut app, 0.0);
            let find = |app: &mut App, predicate: fn(&SceneNode) -> bool| {
                app.world_mut()
                    .query::<(Entity, &SceneNode)>()
                    .iter(app.world())
                    .find(|(_, node)| predicate(node))
                    .unwrap()
                    .0
            };
            let a_key = find(&mut app, |node| matches!(node, SceneNode::SpeedKey(0)));
            let a_glyph = find(&mut app, |node| matches!(node, SceneNode::SpeedKeyLabel(0)));
            let a_note = find(&mut app, |node| matches!(node, SceneNode::SpeedAmount(0)));
            let f_key = find(&mut app, |node| matches!(node, SceneNode::MinusHalfKey));
            let f_glyph = find(&mut app, |node| {
                matches!(node, SceneNode::MinusHalfKeyLabel)
            });
            let f_note = find(&mut app, |node| matches!(node, SceneNode::MinusHalfLabel));
            // This minimal App omits render plugins that install visibility
            // requirements on mesh/text components in the real application.
            for entity in [f_key, f_glyph, f_note] {
                app.world_mut()
                    .entity_mut(entity)
                    .insert(Visibility::Inherited);
            }
            assert_eq!(
                app.world().get::<Mesh2d>(f_key).unwrap().0,
                app.world().get::<Mesh2d>(a_key).unwrap().0
            );
            assert_eq!(
                app.world().get::<Transform>(f_key).unwrap().scale,
                app.world().get::<Transform>(a_key).unwrap().scale
            );
            assert_eq!(
                app.world().get::<TextFont>(f_glyph).unwrap().font_size,
                app.world().get::<TextFont>(a_glyph).unwrap().font_size
            );
            assert_eq!(
                app.world().get::<TextFont>(f_note).unwrap().font_size,
                app.world().get::<TextFont>(a_note).unwrap().font_size
            );
            assert_eq!(app.world().get::<Text2d>(f_glyph).unwrap().0, "f");
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
            let key_position = app.world().get::<Transform>(f_key).unwrap().translation;
            let note_position = app.world().get::<Transform>(f_note).unwrap().translation;
            assert_eq!(note_position.y, key_position.y);
            assert!(
                (note_position.x - key_position.x - 16.0 * scene::ui_scale(size)).abs() < 0.001
            );
            let key_color = |app: &App, key| {
                let handle = app
                    .world()
                    .get::<MeshMaterial2d<ColorMaterial>>(key)
                    .unwrap();
                app.world()
                    .resource::<Assets<ColorMaterial>>()
                    .get(&handle.0)
                    .unwrap()
                    .color
            };
            assert_eq!(key_color(&app, f_key), hud::KEYCAP);

            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyF);
            advance(&mut app, 0.0);
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
            assert_eq!(key_color(&app, f_key), Color::srgb_u8(0xAE, 0xBB, 0xA3));
            assert_eq!(key_color(&app, a_key), hud::KEYCAP);
            advance(&mut app, 0.0); // The action label stays fixed while held.
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyF);
            advance(&mut app, 0.0);
            assert_eq!(key_color(&app, f_key), hud::KEYCAP);
            tap(&mut app, &[KeyCode::KeyF]);
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
            tap(&mut app, &[KeyCode::KeyF]);
            tap(&mut app, &[KeyCode::KeyL]);
            settle(&mut app);
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
            assert_eq!(
                app.world()
                    .resource::<Motion>()
                    .exact_position()
                    .axis_label(0),
                "0.5"
            );
            start_recording(&mut app);
            tap(&mut app, &[KeyCode::KeyF]);
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
            tap(&mut app, &[KeyCode::KeyG]);
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
            tap(&mut app, &[KeyCode::Tab]);
            tap(&mut app, &[KeyCode::KeyF]);
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
            for entity in [f_key, f_glyph, f_note] {
                assert_eq!(
                    app.world().get::<Visibility>(entity),
                    Some(&Visibility::Hidden)
                );
            }
            tap(&mut app, &[KeyCode::Tab]);
            for entity in [f_key, f_glyph, f_note] {
                assert_eq!(
                    app.world().get::<Visibility>(entity),
                    Some(&Visibility::Inherited)
                );
            }
            assert_eq!(app.world().get::<Text2d>(f_note).unwrap().0, "−S");
        }
    }
}

#[test]
fn c_cancels_recording_and_wins_over_same_update_g_f_cycle_and_direction_input() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        for recording in [false, true] {
            let mut app = app(mode);
            if recording {
                start_recording(&mut app);
                tap(&mut app, &[KeyCode::KeyF, KeyCode::KeyG]);
                tap(&mut app, &[KeyCode::KeyL]);
                tap(&mut app, &[KeyCode::KeyF]);
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(KeyCode::KeyK);
                advance(&mut app, 0.0);
                assert!(app.world().resource::<DirectionChords>().pending());
            }
            let distance = app.world().resource::<Motion>().distance_label();
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                for key in [KeyCode::KeyC, KeyCode::KeyG, KeyCode::KeyF, KeyCode::KeyL] {
                    keys.press(key);
                }
            }
            advance(&mut app, 0.0);
            let motion = app.world().resource::<Motion>();
            assert!(!motion.recording() && !motion.replaying() && !motion.moving());
            assert_eq!(motion.cell, [0, 0]);
            assert_eq!(motion.moves(), 0);
            assert_eq!(motion.distance_label(), distance);
            assert_eq!(motion.cycle_depth(), 0);
            assert!(!app.world().resource::<DirectionChords>().pending());
            for _ in 0..4 {
                advance(&mut app, 0.1);
            }
            assert!(!app.world().resource::<Motion>().recording());
            assert_eq!(app.world().resource::<Motion>().moves(), 0);
        }
    }
}

#[test]
fn c_alone_cancels_a_long_paste_even_while_it_is_recording() {
    let mut app = app(MotionMode::None);
    app.world_mut()
        .resource_mut::<TextBuffer>()
        .paste(&format!("g{}lg", "a".repeat(10_000)));
    advance(&mut app, 0.0);
    assert!(app.world().resource::<Motion>().recording());
    assert!(app.world().resource::<TextBuffer>().pending());
    tap(&mut app, &[KeyCode::KeyC]);
    assert!(!app.world().resource::<TextBuffer>().pending());
    let motion = app.world().resource::<Motion>();
    assert!(!motion.recording() && !motion.replaying());
    assert_eq!(motion.cell, [0, 0]);
    assert_eq!(motion.moves(), 0);
}

#[test]
fn pasted_g_records_f_halves_and_a_pasted_c_invalidates_the_whole_script() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode);
        paste(&mut app, "gfjg");
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.exact_position().axis_label(1), "-0.5");
        assert_eq!(motion.moves(), 1);
        tap(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyC]);
        assert_eq!(app.world().resource::<MemoryClipboard>().text, "gfjg");
        tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyV]);
        settle(&mut app);
        assert_eq!(app.world().resource::<Motion>().cell, [0, -1]);
        assert_eq!(app.world().resource::<Motion>().moves(), 2);

        paste(&mut app, "lcglg");
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert!(!motion.recording() && !motion.replaying());
        assert_eq!(motion.cell, [0, -1]);
        assert_eq!(motion.moves(), 2);
        assert_eq!(motion.last_move_text(), Some("gfjg"));
        assert!(!app.world().resource::<TextBuffer>().pending());

        // Old F-delimited text is no longer a recording alias.
        paste(&mut app, "flf");
        settle(&mut app);
        assert_eq!(
            app.world()
                .resource::<Motion>()
                .exact_position()
                .axis_label(0),
            "0.5"
        );
        assert_eq!(app.world().resource::<Motion>().distance_label(), "0.5");
        assert_eq!(
            app.world().resource::<Motion>().last_move_text(),
            Some("fl")
        );
        assert_eq!(app.world().resource::<Motion>().moves(), 3);
        assert!(!app.world().resource::<Motion>().recording());
    }
}

#[test]
fn pasted_g_cycles_repeat_the_body_and_round_trip_through_copy() {
    for (program, canonical, cell) in [
        ("dglg", "dglg", [6, 0]),
        ("dgdglgg", "dgdglgg", [36, 0]),
        ("gagllgg", "gagllgg", [4, 0]),
        ("gasdgkkgg", "gdsagkkgg", [0, 20]),
        // A half-cell counter rounds up to one nested pass.
        ("gfglgg", "gfglgg", [1, 0]),
    ] {
        let mut app = app(MotionMode::None);
        paste(&mut app, program);
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, cell, "{program}");
        assert_eq!(motion.moves(), 1, "{program}");
        assert_eq!(motion.last_move_text(), Some(canonical));
        assert_eq!(motion.distance_label(), "1");
        assert!(!motion.recording() && !motion.replaying());

        paste(&mut app, canonical);
        settle(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [cell[0] * 2, cell[1] * 2]);
        assert_eq!(motion.moves(), 2);
    }
}

#[test]
fn physical_and_text_commands_share_counter_cycle_and_half_distance_semantics() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        for program in [
            "dglg",
            "dgdglgg",
            "gagllgg",
            "gasdgkkgg",
            "dgdjdhdkdlg",
            "gagagaf;kl;gjgfhg",
            "gfjfkg",
            "asdg",
            "affff",
            "gaffflg",
            "gljfgaglgkgkg",
            "gaglgfklg",
        ] {
            let mut physical = app(mode);
            for command in command::parse(program).unwrap() {
                let keys = match command {
                    command::Command::Charge(1) => vec![KeyCode::KeyA],
                    command::Command::Charge(3) => vec![KeyCode::KeyS],
                    command::Command::Charge(5) => vec![KeyCode::KeyD],
                    command::Command::Charge(_) => unreachable!(),
                    command::Command::MinusHalf => vec![KeyCode::KeyF],
                    command::Command::ReverseInk => vec![KeyCode::Quote],
                    command::Command::Cycle => vec![KeyCode::KeyG],

                    command::Command::Vector(_) => unreachable!("physical chord fixture"),
                    command::Command::Move(directions) => directions
                        .into_iter()
                        .map(|direction| KEY_CODES[direction.index()])
                        .collect(),
                };
                tap(&mut physical, &keys);
            }
            settle(&mut physical);
            let mut pasted = app(mode);
            paste(&mut pasted, program);
            settle(&mut pasted);
            let physical = physical.world().resource::<Motion>();
            let pasted = pasted.world().resource::<Motion>();
            assert_eq!(
                physical.exact_position(),
                pasted.exact_position(),
                "{program}"
            );
            assert_eq!(physical.moves(), pasted.moves(), "{program}");
            assert_eq!(
                physical.last_move_text(),
                pasted.last_move_text(),
                "{program}"
            );
            assert_eq!(
                physical.distance_label(),
                pasted.distance_label(),
                "{program}"
            );
            assert_eq!(physical.hold_label(), pasted.hold_label(), "{program}");
        }
    }
}

#[test]
fn scheduling_a_level_transition_preserves_the_final_arrival_sound() {
    let mut app = mode_app(Mode::Level(0));
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    app.world_mut().resource_mut::<TextBuffer>().paste("sll");
    advance(&mut app, 0.0);
    assert!(app.world().resource::<Game>().transitioning());
    assert!(!app.world().resource::<TextBuffer>().pending());
    assert!(app.world().resource::<Arrival>().0);
}

#[test]
fn private_batch_started_behind_a_live_animation_is_immediately_copyable() {
    let mut motion = Motion::default();
    let viewport = Vec2::new(960.0, 640.0);
    let input = command::Command::Move(vec![Direction::Down]).input(&mut motion);
    motion.handle_input(input, 0.0, true, MotionMode::Full, viewport);
    assert_eq!(motion.last_move_text(), Some("j"));
    let program = format!("g{}g{}glhggg", "d".repeat(200), "d".repeat(200));
    let commands = command::parse(&program).unwrap();
    let last = commands.len() - 1;
    for (index, command) in commands.into_iter().enumerate() {
        let mode = if index == last {
            MotionMode::None
        } else {
            MotionMode::Full
        };
        let input = command.input(&mut motion);
        motion.handle_input(input, 0.0, true, mode, viewport);
    }
    assert!(motion.replaying());
    assert_eq!(motion.cell, [0, 0]);
    assert_eq!(motion.moves(), 1);
    assert!(motion.last_move_text().unwrap().starts_with('g'));
    assert!(command::parse(motion.last_move_text().unwrap()).is_some());
}

// Use Bevy's real deferred-read handle without accessing the OS/browser clipboard.
struct DelayedClipboard {
    read: Option<bevy::clipboard::ClipboardRead>,
    reads: usize,
}
impl ClipboardText for DelayedClipboard {
    fn read_text(&mut self) -> bevy::clipboard::ClipboardRead {
        self.reads += 1;
        self.read.take().unwrap()
    }
    fn write_text(&mut self, _: &str) {}
}

#[test]
fn asynchronous_paste_survives_shortcut_release_and_only_reads_once() {
    use bevy::{
        clipboard::ClipboardRead,
        platform::sync::{Arc, Mutex},
    };
    let result = Arc::new(Mutex::new(None));
    let mut clipboard = DelayedClipboard {
        read: Some(ClipboardRead::Pending(result.clone())),
        reads: 0,
    };
    let mut buffer = TextBuffer::default();
    let mut motion = Motion::default();
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::ControlLeft);
    keys.press(KeyCode::KeyV);
    buffer::shortcuts(&keys, &motion, &mut buffer, &mut clipboard);
    buffer::shortcuts(&keys, &motion, &mut buffer, &mut clipboard);
    assert_eq!(clipboard.reads, 1);
    assert!(!buffer.pending());
    keys.reset_all();
    *result.lock().unwrap() = Some(Ok("j".into()));
    buffer::shortcuts(&keys, &motion, &mut buffer, &mut clipboard);
    assert!(buffer.pending());
    buffer.advance(
        &mut motion,
        0.0,
        true,
        MotionMode::None,
        Vec2::new(960.0, 640.0),
    );
    assert_eq!(motion.cell, [0, -1]);
    assert_eq!(motion.moves(), 1);
}

#[test]
fn cleared_or_interrupted_async_paste_cannot_arrive_late() {
    use bevy::{
        clipboard::ClipboardRead,
        platform::sync::{Arc, Mutex},
    };
    for interrupt in [false, true] {
        let result = Arc::new(Mutex::new(None));
        let mut clipboard = DelayedClipboard {
            read: Some(ClipboardRead::Pending(result.clone())),
            reads: 0,
        };
        let mut buffer = TextBuffer::default();
        let motion = Motion::default();
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::SuperLeft);
        keys.press(KeyCode::KeyV);
        buffer::shortcuts(&keys, &motion, &mut buffer, &mut clipboard);
        keys.reset_all();
        if interrupt {
            keys.press(KeyCode::KeyC);
            buffer::shortcuts(&keys, &motion, &mut buffer, &mut clipboard);
            keys.reset_all();
        } else {
            // A read not accepted before focus loss must not appear on refocus.
            buffer.cancel_clipboard_read();
        }
        *result.lock().unwrap() = Some(Ok("j".into()));
        buffer::shortcuts(&keys, &motion, &mut buffer, &mut clipboard);
        assert!(!buffer.pending());
        assert_eq!(motion.cell, [0, 0]);
    }
}

#[test]
fn repeat_paste_during_an_accepted_script_does_not_launch_a_late_read() {
    let mut buffer = TextBuffer::default();
    buffer.paste("ll");
    let mut clipboard = MemoryClipboard {
        text: "h".into(),
        ..default()
    };
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::SuperLeft);
    keys.press(KeyCode::KeyV);
    buffer::shortcuts(&keys, &Motion::default(), &mut buffer, &mut clipboard);
    assert_eq!(clipboard.reads, 0);
    assert!(buffer.pending());
}

#[test]
fn failed_async_paste_leaves_movement_untouched() {
    use bevy::clipboard::{ClipboardError, ClipboardRead};
    let mut clipboard = DelayedClipboard {
        read: Some(ClipboardRead::Ready(Err(
            ClipboardError::ContentNotAvailable,
        ))),
        reads: 0,
    };
    let mut buffer = TextBuffer::default();
    let motion = Motion::default();
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::ControlLeft);
    keys.press(KeyCode::KeyV);
    buffer::shortcuts(&keys, &motion, &mut buffer, &mut clipboard);
    assert!(!buffer.pending());
    assert_eq!(motion.cell, [0, 0]);
    assert_eq!(motion.moves(), 0);
}

#[test]
#[ignore = "uses the real system clipboard; run explicitly with --ignored"]
fn native_clipboard_transport_round_trip() {
    // Never log clipboard text; restore its original text even on assertion failure.
    struct Restore {
        clipboard: bevy::clipboard::Clipboard,
        original: String,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            self.clipboard.set_text(self.original.as_str()).unwrap();
        }
    }
    let mut clipboard = bevy::clipboard::Clipboard::default();
    let original = clipboard.fetch_text().poll_result().unwrap().unwrap();
    let mut restore = Restore {
        clipboard,
        original,
    };
    let mut motion = Motion::default();
    let viewport = Vec2::new(960.0, 640.0);
    let input = command::Command::Move(vec![Direction::Down]).input(&mut motion);
    motion.handle_input(input, 0.0, true, MotionMode::None, viewport);
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::SuperLeft);
    keys.press(KeyCode::KeyC);
    let mut buffer = TextBuffer::default();
    buffer::shortcuts(&keys, &motion, &mut buffer, &mut restore.clipboard);
    assert_eq!(
        restore
            .clipboard
            .fetch_text()
            .poll_result()
            .unwrap()
            .unwrap(),
        "j"
    );
    restore
        .clipboard
        .set_text("g d u d j d h d k d l g")
        .unwrap();
    keys.release(KeyCode::KeyC);
    keys.press(KeyCode::KeyV);
    keys.clear_just_pressed(KeyCode::KeyC);
    buffer::shortcuts(&keys, &motion, &mut buffer, &mut restore.clipboard);
    buffer.advance(&mut motion, 0.0, true, MotionMode::None, viewport);
    assert_eq!(motion.cell, [0, -1]);
    assert_eq!(motion.moves(), 2);
    assert_eq!(motion.last_move_text(), Some("dgdjdhdkdlg"));
}

#[test]
fn canvas_physical_and_pasted_scoped_ink_copy_and_replay_the_same_picture() {
    let program = "'g'll'lg";
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        for physical in [true, false] {
            let mut app = with_clipboard(mode_app(Mode::Canvas));
            app.world_mut().resource_mut::<Preferences>().motion = mode;
            advance(&mut app, 0.0);
            if physical {
                for keys in [
                    &[KeyCode::Quote, KeyCode::KeyG][..],
                    &[KeyCode::Quote, KeyCode::KeyL],
                    &[KeyCode::KeyL],
                    &[KeyCode::Quote, KeyCode::KeyL],
                    &[KeyCode::KeyG],
                ] {
                    tap(&mut app, keys);
                }
            } else {
                paste(&mut app, program);
            }
            settle(&mut app);
            let m = app.world().resource::<Motion>();
            assert_eq!(m.cell, [3, 0]);
            assert!(m.counter_draws_ink());
            assert_eq!(m.moves(), 1);
            assert_eq!(m.last_move_text(), Some(program));
            let segments = m.ink.segments([0, 0], [-10, 10, -10, 10]);
            assert!(segments.contains(&(Vec2::ZERO, Vec2::X)));
            assert!(!segments.contains(&(Vec2::X, Vec2::X * 2.0)));
            assert!(segments.contains(&(Vec2::X * 2.0, Vec2::X * 3.0)));
            tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyC]);
            assert_eq!(app.world().resource::<MemoryClipboard>().text, program);
            tap(&mut app, &[KeyCode::SuperLeft, KeyCode::KeyV]);
            settle(&mut app);
            assert_eq!(app.world().resource::<Motion>().cell, [6, 0]);
            assert_eq!(app.world().resource::<Motion>().moves(), 2);
        }
    }
}

#[test]
fn only_the_quote_key_reverses_live_ink() {
    let mut app = app(MotionMode::Full);
    tap(&mut app, &[KeyCode::Semicolon]);
    tap(&mut app, &[KeyCode::KeyL]);
    settle(&mut app);
    assert_eq!(app.world().resource::<Motion>().last_move_text(), Some("l"));

    tap(&mut app, &[KeyCode::Quote]);
    tap(&mut app, &[KeyCode::KeyL]);
    settle(&mut app);
    assert_eq!(
        app.world().resource::<Motion>().last_move_text(),
        Some("'l")
    );
}

#[test]
fn a_same_frame_apostrophe_opens_a_nested_cycle_before_its_direction() {
    let mut app = app(MotionMode::Full);
    tap(&mut app, &[KeyCode::Quote, KeyCode::KeyG, KeyCode::KeyL]);
    tap(&mut app, &[KeyCode::Quote, KeyCode::KeyG, KeyCode::KeyK]);
    assert_eq!(app.world().resource::<Motion>().nested_cycle_depth(), 1);
    tap(&mut app, &[KeyCode::KeyG]);
    tap(&mut app, &[KeyCode::KeyG]);
    settle(&mut app);
    let m = app.world().resource::<Motion>();
    assert_eq!(m.last_move_text(), Some("'gl'gkgg"));
    assert_eq!(m.cell, [1, 1]);
    assert!(m.counter_draws_ink());
    let marks = m.ink.segments([0, 0], [-3, 3, -3, 3]);
    assert!(!marks.contains(&(Vec2::ZERO, Vec2::X)));
    assert!(marks.contains(&(Vec2::X, Vec2::ONE)));
}

#[test]
fn queued_text_owns_apostrophe_and_invalid_paste_never_applies_valid_prefix() {
    let mut app = app(MotionMode::Full);
    paste(&mut app, "'l!");
    settle(&mut app);
    assert!(app.world().resource::<Motion>().counter_draws_ink());
    paste(&mut app, "ldl");
    assert!(app.world().resource::<TextBuffer>().pending());
    tap(&mut app, &[KeyCode::Quote]);
    settle(&mut app);
    let m = app.world().resource::<Motion>();
    assert!(m.counter_draws_ink());
    assert_eq!(m.last_move_text(), Some("dl"));
    assert_eq!(m.cell, [7, 0]);
}
