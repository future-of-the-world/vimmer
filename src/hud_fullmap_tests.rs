use super::*;
use crate::{
    game::{Game, Mode},
    level::Levels,
    map_view::MapState,
    mission::Mission,
    tests::advance,
};
use bevy::{
    audio::AudioSource,
    text::{FontSize, GlyphAtlasInfo, PositionedGlyph},
};

// Supply deterministic measured extents without a GPU/font loader. Label/font/position
// comparisons still run the actual normal painters and the shared island fitter.
fn measured_layout(
    mut texts: Query<(&Text2d, &TextFont, Option<&SceneNode>, &mut TextLayoutInfo)>,
) {
    for (text, font, node, mut layout) in &mut texts {
        let FontSize::Px(px) = font.font_size else {
            panic!("pixel font")
        };
        layout.size = Vec2::new(text.chars().count() as f32 * px * 0.6, px * 1.2);
        if matches!(node, Some(SceneNode::Counter)) {
            layout.scale_factor = 2.0;
            if layout.glyphs.is_empty() {
                layout.glyphs.push(PositionedGlyph {
                    position: Vec2::new(8.0, 14.0),
                    atlas_info: GlyphAtlasInfo {
                        texture: default(),
                        rect: Rect::from_corners(Vec2::new(30.0, 20.0), Vec2::new(38.0, 36.0)),
                        offset: Vec2::ZERO,
                        is_alpha_mask: true,
                    },
                    section_index: 0,
                    line_index: 0,
                });
            }
        }
    }
}
fn app(mode: Mode, size: Vec2, state: usize) -> App {
    let mut app = crate::tests::mode_app(mode);
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .init_resource::<Assets<AudioSource>>()
        .init_resource::<Assets<Font>>()
        .add_systems(Startup, crate::setup)
        .add_systems(
            Update,
            (
                crate::paint,
                scene::paint,
                measured_layout,
                paint,
                apply_visibility,
            )
                .chain()
                .after(crate::game::update),
        );
    crate::tests::window_mut(&mut app)
        .resolution
        .set(size.x, size.y);
    if matches!(mode, Mode::Level(_)) {
        app.world_mut().resource_mut::<Levels>().0[0].name = "Budget · author".into();
    }
    advance(&mut app, 0.0);
    match state {
        1 => {
            let mut m = app.world_mut().resource_mut::<Motion>();
            m.subtract_half();
            m.add_speed(5);
            m.hold_input(true, true);
            m.tick(0.0, &[], [false; 4], true, true, size);
            m.cycle_input(true, false, Vec::new());
            m.tick(0.0, &[], [false; 4], true, true, size);
        }
        2 if matches!(mode, Mode::Level(_)) => {
            app.world_mut().resource_mut::<Game>().notice = "Move limit - restarting".into();
        }
        3 => {
            app.world_mut().resource_mut::<Motion>().cell = [(1_i64 << 58) + 7, -(1_i64 << 59) + 1];
            app.world_mut().resource_mut::<Mission>().target = [-(1_i64 << 58), 1_i64 << 59];
        }
        4 => {
            crate::tests::start_recording(&mut app);
            crate::tests::tap(&mut app, &[KeyCode::KeyL]);
            crate::tests::finish_recording(&mut app);
        }
        _ => {}
    }
    advance(&mut app, 0.0);
    app
}
fn headers(app: &mut App) -> Vec<(Entity, String, FontSize, Vec3, Vec3)> {
    let mut q = app.world_mut().query::<(
        Entity,
        Option<&SceneNode>,
        Option<&WorldNode>,
        &Text2d,
        &TextFont,
        &Transform,
    )>();
    let mut rows = q
        .iter(app.world())
        .filter(|(_, n, w, ..)| text_group(*n, *w).is_some_and(Group::read_only_header))
        .map(|(e, _, _, text, font, t)| (e, text.0.clone(), font.font_size, t.translation, t.scale))
        .collect::<Vec<_>>();
    rows.sort_by_key(|r| r.0);
    rows
}
fn paper(app: &mut App) -> Vec<(usize, Option<Rect>, Vec2, Vec3)> {
    let mut q = app.world_mut().query::<(&Island, &Transform)>();
    let mut rows = q
        .iter(app.world())
        .filter(|(i, _)| i.group.read_only_header())
        .map(|(i, t)| (i.group as usize, i.rectangle, i.size, t.translation))
        .collect::<Vec<_>>();
    rows.sort_by_key(|r| r.0);
    rows
}
#[test]
fn hub_omits_prompt_and_status_rows_without_hiding_mode_portals() {
    for size in [Vec2::new(440.0, 320.0), Vec2::new(960.0, 640.0)] {
        for notice in ["", "Back at hub - choose a mode"] {
            let mut app = app(Mode::Hub, size, 0);
            app.world_mut().resource_mut::<Game>().notice = notice.into();
            advance(&mut app, 0.0);
            let mut texts = app.world_mut().query::<(&WorldNode, &Text2d, &Transform)>();
            for (node, text, transform) in texts.iter(app.world()) {
                if matches!(
                    node,
                    WorldNode::MissionLabel | WorldNode::MissionCoordinates | WorldNode::Clock
                ) {
                    assert!(text.0.is_empty());
                } else if matches!(node, WorldNode::PortalLabel(_)) {
                    assert!(!text.0.is_empty());
                    assert!(transform.scale.x > 0.0);
                }
            }
            let mut islands = app.world_mut().query::<(&Island, &Transform)>();
            for (island, transform) in islands.iter(app.world()) {
                if matches!(island.group, Group::Mission | Group::Clock) {
                    assert!(island.rectangle.is_none());
                    assert_eq!(transform.scale, Vec3::ZERO);
                } else if matches!(island.group, Group::Coordinates | Group::Mode) {
                    assert!(island.rectangle.is_some());
                    assert!(transform.scale.x > 0.0);
                }
            }
        }
    }
}

#[test]
fn canvas_omits_mission_and_status_text_even_during_holds() {
    for size in [Vec2::new(440.0, 320.0), Vec2::new(960.0, 640.0)] {
        for fullmap in [false, true] {
            let mut app = app(Mode::Canvas, size, 0);
            app.world_mut().resource_mut::<MapState>().active = fullmap;
            advance(&mut app, 0.0);
            for key in [KeyCode::Backspace, KeyCode::Escape] {
                let mut texts = app.world_mut().query::<(&WorldNode, &Text2d)>();
                for (node, text) in texts.iter(app.world()) {
                    if matches!(
                        node,
                        WorldNode::MissionLabel | WorldNode::MissionCoordinates | WorldNode::Clock
                    ) {
                        assert!(text.0.is_empty(), "Canvas has no idle mission/status row");
                    }
                }
                let mut islands = app.world_mut().query::<(&Island, &Transform)>();
                for (island, transform) in islands.iter(app.world()) {
                    if matches!(island.group, Group::Mission | Group::Clock) {
                        assert!(island.rectangle.is_none());
                        assert_eq!(transform.scale, Vec3::ZERO);
                    } else if matches!(island.group, Group::Coordinates | Group::Mode) {
                        assert!(island.rectangle.is_some());
                        assert!(transform.scale.x > 0.0);
                    }
                }
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(key);
                advance(&mut app, 0.0);
                advance(&mut app, 0.25);
                let mut islands = app.world_mut().query::<&Island>();
                let clock = islands
                    .iter(app.world())
                    .find(|i| i.group == Group::Clock)
                    .unwrap();
                assert!(
                    clock.rectangle.is_none(),
                    "hold progress belongs in the footer"
                );
                let clear = islands
                    .iter(app.world())
                    .find(|i| i.group == Group::ClearInk)
                    .unwrap();
                assert_eq!(
                    clear.rectangle.is_some(),
                    !fullmap || key == KeyCode::Escape
                );
                if !fullmap && key == KeyCode::Backspace {
                    let mut notes = app
                        .world_mut()
                        .query::<(&SceneNode, &Text2d, &Visibility)>();
                    let (_, text, visible) = notes
                        .iter(app.world())
                        .find(|(node, ..)| matches!(node, SceneNode::ClearInkLabel))
                        .unwrap();
                    assert_eq!(text.0, "del / hold to clear  25%");
                    assert_eq!(*visible, Visibility::Inherited);
                }
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .release(key);
                advance(&mut app, 0.0);
            }
            let mut texts = app.world_mut().query::<(&WorldNode, &Text2d)>();
            assert!(
                texts
                    .iter(app.world())
                    .filter(|(n, _)| matches!(n, WorldNode::Clock))
                    .all(|(_, text)| text.0.is_empty())
            );
        }
    }
}

#[test]
fn canvas_notes_stay_below_tab_with_aligned_slashes_and_matching_hold_progress() {
    use crate::game::HeldAction;
    for size in [
        Vec2::new(440.0, 320.0),
        Vec2::new(960.0, 640.0),
        Vec2::new(1280.0, 900.0),
    ] {
        let mut app = app(Mode::Canvas, size, 1);
        for (key, action) in [
            (KeyCode::Escape, HeldAction::Hub),
            (KeyCode::Backspace, HeldAction::Clear),
        ] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            advance(&mut app, 0.0);
            advance(&mut app, 0.25);
            advance(&mut app, 0.25);
            let mut query =
                app.world_mut()
                    .query::<(&SceneNode, &Text2d, &TextFont, &Transform, &Visibility)>();
            let mut rows = query
                .iter(app.world())
                .filter_map(|(node, text, font, transform, visibility)| {
                    let row = match node {
                        SceneNode::ControlsLabel => 0,
                        SceneNode::HubReturnLabel => 1,
                        SceneNode::ClearInkLabel => 2,
                        _ => return None,
                    };
                    assert_eq!(*visibility, Visibility::Inherited);
                    let FontSize::Px(px) = font.font_size else {
                        panic!("pixel font")
                    };
                    let slash = transform.translation.x
                        + text.0.find('/').unwrap() as f32 * px * 0.6 * transform.scale.x;
                    Some((row, text.0.clone(), *transform, slash))
                })
                .collect::<Vec<_>>();
            rows.sort_by_key(|r| r.0);
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].1, "tab / hide controls");
            assert_eq!(
                rows[1].1,
                app.world().resource::<Game>().action_hint(HeldAction::Hub)
            );
            assert_eq!(
                rows[2].1,
                app.world()
                    .resource::<Game>()
                    .action_hint(HeldAction::Clear)
            );
            assert!(
                rows[if action == HeldAction::Hub { 1 } else { 2 }]
                    .1
                    .ends_with("50%")
            );
            for pair in rows.windows(2) {
                assert_eq!(pair[0].2.translation.x, pair[1].2.translation.x);
                assert!(pair[0].2.translation.y > pair[1].2.translation.y);
                assert_eq!(pair[0].2.scale, pair[1].2.scale);
                assert!((pair[0].3 - pair[1].3).abs() < 0.001);
            }
            let footer = scene::FooterLayout::for_game(size, Some(app.world().resource::<Game>()));
            let cursor = |point: Vec2| Vec2::new(point.x + size.x * 0.5, size.y * 0.5 - point.y);
            assert_eq!(
                crate::hit_at_layout(cursor(footer.row(0) + Vec2::X * 30.0), size, &footer),
                Some(crate::Hit::Controls)
            );
            for point in [footer.row(-1), footer.clear()] {
                assert_eq!(
                    crate::hit_at_layout(cursor(point + Vec2::X * 30.0), size, &footer),
                    None,
                    "hold notes are keyboard-only, not instant mouse actions"
                );
            }
            app.world_mut()
                .resource_mut::<Preferences>()
                .controls_hidden = true;
            advance(&mut app, 0.0);
            for (entity, ..) in headers(&mut app) {
                assert_eq!(
                    *app.world().get::<Visibility>(entity).unwrap(),
                    Visibility::Hidden
                );
            }
            app.world_mut()
                .resource_mut::<Preferences>()
                .controls_hidden = false;
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
            advance(&mut app, 0.0);
        }
    }
}

#[test]
fn levels_show_hub_return_note_without_a_doorway_and_map_exit_does_not_arm_it() {
    for size in [Vec2::new(440.0, 320.0), Vec2::new(960.0, 640.0)] {
        for fullmap in [false, true] {
            let mut app = app(Mode::Level(0), size, 0);
            app.world_mut().resource_mut::<MapState>().active = fullmap;
            advance(&mut app, 0.0);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Escape);
            advance(&mut app, 0.0);
            assert!(!app.world().resource::<MapState>().active);
            advance(&mut app, 0.25);
            advance(&mut app, 0.25);
            let mut texts = app
                .world_mut()
                .query::<(&SceneNode, &Text2d, &Transform, &Visibility)>();
            let footer = scene::FooterLayout::for_game(size, Some(app.world().resource::<Game>()));
            let camera = app.world().resource::<Motion>().pose(false).camera;
            for (node, text, transform, visibility) in texts.iter(app.world()) {
                match node {
                    SceneNode::HubReturnLabel => {
                        assert_eq!(
                            text.0,
                            if fullmap {
                                "esc / hold to hub"
                            } else {
                                "esc / hold to hub  50%"
                            }
                        );
                        assert_eq!(*visibility, Visibility::Inherited);
                        assert_eq!(transform.translation.truncate(), camera + footer.row(-1));
                    }
                    SceneNode::ClearInkLabel => assert_eq!(*visibility, Visibility::Hidden),
                    _ => {}
                }
            }
            let mut world = app
                .world_mut()
                .query::<(&WorldNode, Option<&Text2d>, &Transform, &Visibility)>();
            for (node, text, transform, visibility) in world.iter(app.world()) {
                match node {
                    WorldNode::HubTile | WorldNode::HubLabel => {
                        assert_eq!(transform.scale, Vec3::ZERO)
                    }
                    WorldNode::Clock => {
                        assert!(text.unwrap().0.starts_with("moves 0/1   try 1"));
                        assert_eq!(*visibility, Visibility::Inherited);
                        assert!(transform.scale.x > 0.0);
                    }
                    _ => {}
                }
            }
            let cursor = |p: Vec2| Vec2::new(p.x + size.x * 0.5, size.y * 0.5 - p.y);
            for (row, hit) in [(0, crate::Hit::Controls), (1, crate::Hit::Sound)] {
                assert_eq!(
                    crate::hit_at_layout(cursor(footer.row(row) + Vec2::X * 30.0), size, &footer),
                    Some(hit)
                );
            }
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::Escape);
            advance(&mut app, 0.0);
            let mut world = app.world_mut().query::<(&WorldNode, &Text2d)>();
            let clock = world
                .iter(app.world())
                .find(|(node, _)| matches!(node, WorldNode::Clock))
                .unwrap();
            assert!(
                clock.1.0.starts_with("moves 0/1   try 1"),
                "releasing restores the level budget/status"
            );
        }
    }
}

#[test]
fn canvas_pointer_appears_only_after_panning_past_vimmy() {
    let mut app = app(Mode::Canvas, Vec2::new(960.0, 640.0), 0);
    let mut nodes = app.world_mut().query::<(&WorldNode, &Transform)>();
    let mut pointer = |app: &App| {
        *nodes
            .iter(app.world())
            .find(|(node, _)| matches!(node, WorldNode::CanvasPointer))
            .unwrap()
            .1
    };
    for _ in 0..6 {
        crate::tests::tap(&mut app, &[KeyCode::ArrowRight]);
    }
    assert_eq!(pointer(&app).scale, Vec3::ZERO);
    crate::tests::tap(&mut app, &[KeyCode::ArrowRight]);
    let arrow = pointer(&app);
    assert_eq!(arrow.scale, Vec3::ONE);
    assert!((arrow.rotation * Vec3::X).x < -0.99);
    crate::tests::tap(&mut app, &[KeyCode::ArrowLeft]);
    assert_eq!(pointer(&app).scale, Vec3::ZERO);
    crate::tests::tap(&mut app, &[KeyCode::ArrowRight]);
    crate::tests::tap(&mut app, &[KeyCode::Backslash]);
    assert_eq!(pointer(&app).scale, Vec3::ZERO);
}

#[test]
fn canvas_return_does_not_duplicate_progress_in_the_header_or_add_world_guidance() {
    for size in [Vec2::new(440.0, 320.0), Vec2::new(960.0, 640.0)] {
        let mut app = app(Mode::Canvas, size, 0);
        app.add_systems(Update, crate::minimap::paint.after(crate::game::update));
        for fullmap in [false, true] {
            app.world_mut().resource_mut::<MapState>().active = fullmap;
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Escape);
            advance(&mut app, 0.0);
            advance(&mut app, 0.25);
            advance(&mut app, 0.25);
            let mut nodes = app
                .world_mut()
                .query::<(&WorldNode, &Transform, Option<&Text2d>, &Visibility)>();
            for (node, transform, text, visibility) in nodes.iter(app.world()) {
                match node {
                    WorldNode::Goal
                    | WorldNode::GoalFill
                    | WorldNode::Completion
                    | WorldNode::CanvasPointer
                    | WorldNode::Compass
                    | WorldNode::Halo
                    | WorldNode::HubTile
                    | WorldNode::HubLabel
                    | WorldNode::PortalTile(_)
                    | WorldNode::PortalLabel(_)
                    | WorldNode::PortalArrow(_)
                    | WorldNode::PortalHalo(_) => assert_eq!(transform.scale, Vec3::ZERO),
                    _ => {
                        let expected = match node {
                            WorldNode::MissionLabel | WorldNode::MissionCoordinates => "",
                            WorldNode::Clock => "",
                            WorldNode::ModeLabel => "canvas",
                            _ => unreachable!(),
                        };
                        assert_eq!(text.unwrap().0, expected);
                        assert_eq!(*visibility, Visibility::Inherited);
                        assert!(transform.scale.x > 0.0);
                    }
                }
            }
            let mut mini = app
                .world_mut()
                .query::<(&crate::minimap::Node, &Transform)>();
            for (node, transform) in mini.iter(app.world()) {
                if matches!(node, crate::minimap::Node::Target) {
                    assert_eq!(transform.scale, Vec3::ZERO);
                }
            }
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::Escape);
            advance(&mut app, 0.0);
        }
    }
}

#[test]
fn fullmap_reuses_normal_header_content_fonts_alignment_and_hugging_paper_rows() {
    for mode in [Mode::Journey, Mode::Level(0), Mode::Canvas] {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(1280.0, 900.0),
        ] {
            for state in 0..5 {
                let mut app = app(mode, size, state);
                let normal = headers(&mut app);
                let normal_paper = paper(&mut app);
                assert_eq!(normal.len(), 5);
                assert_eq!(normal_paper.len(), 4);
                let current = normal
                    .iter()
                    .find(|row| {
                        matches!(
                            app.world().get::<SceneNode>(row.0),
                            Some(SceneNode::Coordinates)
                        )
                    })
                    .unwrap();
                let mode_label = normal
                    .iter()
                    .find(|row| {
                        matches!(
                            app.world().get::<WorldNode>(row.0),
                            Some(WorldNode::ModeLabel)
                        )
                    })
                    .unwrap();
                assert_eq!(current.2, mode_label.2);
                assert_eq!(current.3.y, mode_label.3.y);
                let canvas_playback = mode == Mode::Canvas && state == 4;
                if mode == Mode::Canvas {
                    assert_eq!(
                        mode_label.1,
                        if canvas_playback {
                            "shift / speed 1"
                        } else {
                            "canvas"
                        }
                    );
                }
                if !mode.has_mission() {
                    let position = app.world().resource::<Motion>().exact_position();
                    assert_eq!(
                        current.1,
                        format!("{}:{}", position.axis_label(0), position.axis_label(1))
                    );
                    let coord_card = normal_paper[Group::Coordinates as usize].1.unwrap();
                    let mode_card = normal_paper[Group::Mode as usize].1.unwrap();
                    assert!((coord_card.min.x + mode_card.max.x).abs() < 0.001);
                    if state != 3 && !canvas_playback {
                        assert_eq!(current.4, mode_label.4);
                        assert_eq!(coord_card.min.y, mode_card.min.y);
                        assert_eq!(coord_card.max.y, mode_card.max.y);
                    }
                }
                if mode.has_mission() {
                    let label = normal
                        .iter()
                        .find(|row| {
                            matches!(
                                app.world().get::<WorldNode>(row.0),
                                Some(WorldNode::MissionLabel)
                            )
                        })
                        .unwrap();
                    assert_eq!(label.1, "mission");
                    let target = normal
                        .iter()
                        .find(|row| {
                            matches!(
                                app.world().get::<WorldNode>(row.0),
                                Some(WorldNode::MissionCoordinates)
                            )
                        })
                        .unwrap();
                    assert_eq!(
                        current.3.x, target.3.x,
                        "mission coordinate columns must stay aligned"
                    );
                    assert_eq!(current.2, target.2, "coordinate fonts stay aligned");
                    assert_eq!(current.4, target.4, "coordinate glyph scales stay aligned");
                }
                if mode == Mode::Level(0) && state != 2 {
                    assert!(normal.iter().any(|r| r.1.contains("Budget · author")));
                }
                app.world_mut().resource_mut::<MapState>().active = true;
                advance(&mut app, 0.0);
                let full = headers(&mut app);
                let full_paper = paper(&mut app);
                for (normal, full) in normal.iter().zip(&full) {
                    assert_eq!(
                        (&normal.0, &normal.1, &normal.2),
                        (&full.0, &full.1, &full.2)
                    );
                    assert_eq!(normal.3.truncate(), full.3.truncate());
                    assert_eq!(normal.4, full.4);
                    assert_eq!(normal.3.z, 101.0);
                    assert_eq!(full.3.z, 123.0);
                    assert_eq!(
                        *app.world().get::<Visibility>(full.0).unwrap(),
                        Visibility::Inherited
                    );
                }
                for (normal, full) in normal_paper.iter().zip(&full_paper) {
                    assert_eq!(
                        (&normal.0, &normal.1, &normal.2),
                        (&full.0, &full.1, &full.2)
                    );
                    assert_eq!(normal.3.truncate(), full.3.truncate());
                    assert_eq!(normal.3.z, 90.0);
                    assert_eq!(full.3.z, 122.0);
                }
                let mut q = app.world_mut().query::<(
                    Option<&SceneNode>,
                    Option<&WorldNode>,
                    Option<&Island>,
                    &Visibility,
                )>();
                for (node, world, island, visibility) in q.iter(app.world()) {
                    let group = island.map(|i| i.group).or_else(|| text_group(node, world));
                    if is_control(node, world) || island.is_some() {
                        assert_eq!(
                            *visibility,
                            if group.is_some_and(Group::read_only_header) {
                                Visibility::Inherited
                            } else {
                                Visibility::Hidden
                            }
                        );
                    }
                }
                let ctx = crate::minimap::fullmap::context(
                    Some(app.world().resource::<Game>()),
                    Some(app.world().resource::<Levels>()),
                    app.world().resource::<Motion>(),
                    size,
                    true,
                    0.0,
                );
                let content = ctx.content;
                let original_top = size.y * 0.5 - scene::header_height(size) - 20.0;
                if mode == Mode::Canvas {
                    assert!(content.max.y >= original_top + 50.0);
                } else {
                    assert_eq!(content.max.y, original_top);
                }
                for (_, rectangle, _, _) in &full_paper {
                    if let Some(rectangle) = rectangle {
                        assert!(rectangle.min.y > content.max.y + 17.0);
                    }
                }
                app.world_mut()
                    .resource_mut::<Preferences>()
                    .controls_hidden = true;
                advance(&mut app, 0.0);
                for (e, ..) in &full {
                    assert_eq!(
                        *app.world().get::<Visibility>(*e).unwrap(),
                        Visibility::Hidden
                    );
                }
                app.world_mut()
                    .resource_mut::<Preferences>()
                    .controls_hidden = false;
                app.world_mut().resource_mut::<MapState>().active = false;
                advance(&mut app, 0.0);
                assert_eq!(headers(&mut app), normal);
                assert_eq!(paper(&mut app), normal_paper);
            }
        }
    }
}

#[test]
fn canvas_only_closes_the_escape_gap_and_keeps_tab_clickable() {
    let mut app = app(Mode::Canvas, Vec2::new(440.0, 320.0), 0);
    app.insert_resource(Game::canvas_only(crate::world::DEFAULT_SEED));
    advance(&mut app, 0.0);

    let mut q = app
        .world_mut()
        .query::<(&SceneNode, &Text2d, &Visibility, &Transform)>();
    let mut find = |predicate: fn(&SceneNode) -> bool| {
        q.iter(app.world())
            .find(|(node, ..)| predicate(node))
            .unwrap()
    };
    let (_, esc, visibility, _) = find(|node| matches!(node, SceneNode::HubReturnLabel));
    assert!(esc.0.is_empty());
    assert_eq!(*visibility, Visibility::Hidden);
    let (_, _, visibility, clear) = find(|node| matches!(node, SceneNode::ClearInkLabel));
    assert_eq!(*visibility, Visibility::Inherited);
    let (_, _, _, tab) = find(|node| matches!(node, SceneNode::ControlsLabel));
    let (_, _, _, pen) = find(|node| matches!(node, SceneNode::PenLabel));
    assert_eq!(clear.translation.x, tab.translation.x);
    let (_, label, _, link) = find(|node| matches!(node, SceneNode::LinkLabel));
    assert_eq!(label.0, "; / link");
    let step = link.translation.y - tab.translation.y;
    assert!((pen.translation.y - link.translation.y - step).abs() < 0.001);
    assert!(step > 0.0);
    assert!((tab.translation.y - clear.translation.y - step).abs() < 0.001);
    let camera = app.world().resource::<Motion>().pose(false).camera;
    let tab = tab.translation.truncate() - camera;
    let mut q = app.world_mut().query::<&Island>();
    assert!(
        q.iter(app.world())
            .any(|island| { island.group == Group::HubReturn && island.rectangle.is_none() })
    );

    crate::tests::window_mut(&mut app)
        .set_cursor_position(Some(Vec2::new(tab.x + 220.0 + 30.0, 160.0 - tab.y)));
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    advance(&mut app, 0.0);
    assert!(app.world().resource::<Preferences>().controls_hidden);
}

#[test]
fn interrupt_hint_disappears_when_playback_stops() {
    let mut app = app(Mode::Canvas, Vec2::new(440.0, 320.0), 4);
    let mut labels = app
        .world_mut()
        .query::<(&SceneNode, &Text2d, &Visibility)>();
    let mut visible = |app: &App| {
        labels.iter(app.world()).any(|(node, text, visibility)| {
            matches!(node, SceneNode::CycleLabel)
                && text.0 == "c / interrupt"
                && *visibility == Visibility::Inherited
        })
    };
    assert!(visible(&app));
    crate::tests::tap(&mut app, &[KeyCode::KeyC]);
    assert!(!visible(&app));
}

#[test]
fn navigation_is_centered_in_the_canvas_header_and_follows_control_visibility() {
    for size in [Vec2::new(440.0, 320.0), Vec2::new(960.0, 640.0)] {
        let mut app = app(Mode::Canvas, size, 0);
        let mut query = app.world_mut().query::<(Entity, &SceneNode, &Transform)>();
        let [cycle, export, text, sound, clear, zoom, pan, follow] = [
            SceneNode::HoldLabel,
            SceneNode::ExportLabel,
            SceneNode::TextLabel,
            SceneNode::SoundLabel,
            SceneNode::ClearInkLabel,
            SceneNode::ZoomLabel,
            SceneNode::PanLabel,
            SceneNode::FollowLabel,
        ]
        .map(|kind| {
            query
                .iter(app.world())
                .find(|(_, node, _)| std::mem::discriminant(*node) == std::mem::discriminant(&kind))
                .map(|(entity, _, transform)| (entity, transform.translation))
                .unwrap()
        });
        assert_eq!(app.world().get::<Text2d>(export.0).unwrap().0, "e / export");
        assert_eq!(app.world().get::<Text2d>(text.0).unwrap().0, "t / text");
        assert_eq!(
            app.world().get::<Text2d>(zoom.0).unwrap().0,
            "i o / zoom - +"
        );
        let step = export.1.y - text.1.y;
        let pitch = if size.y < 360.0 { 12.8 } else { 15.0 };
        assert!((step - pitch).abs() < 0.001);
        for (entity, _) in [zoom, pan, follow] {
            assert_eq!(
                app.world().get::<Transform>(entity).unwrap().scale.x,
                scene::ui_scale(size)
            );
        }
        let camera = app.world().resource::<Motion>().pose(false).camera;
        assert_eq!(app.world().get::<Text2d>(pan.0).unwrap().0.trim(), "/ pan");
        assert_eq!(
            app.world().get::<Text2d>(follow.0).unwrap().0,
            "unfollow  \\"
        );
        assert_eq!(clear.1.y - camera.y, -size.y * 0.5 + 12.0);
        let row = if size.x == 440.0 {
            51.0
        } else {
            scene::HEADER_TOP_ROW
        };
        assert_eq!(follow.1.y - camera.y, size.y * 0.5 - row);
        assert_eq!(zoom.1.y, pan.1.y);
        assert_eq!(pan.1.y, follow.1.y);
        assert!(zoom.1.x < pan.1.x && pan.1.x < follow.1.x);
        let mut cards = app.world_mut().query::<&Island>();
        let mut card = |group| {
            cards
                .iter(app.world())
                .find(|i| i.group == group)
                .unwrap()
                .rectangle
                .unwrap()
        };
        let strip = card(Group::Zoom).union(card(Group::Follow));
        assert!(strip.center().x.abs() < 1.0);
        for corner in [Group::Coordinates, Group::Mode] {
            assert!(strip.intersect(card(corner)).is_empty());
        }
        assert_eq!(app.world().get::<Children>(pan.0).unwrap().len(), 4);
        assert_eq!(app.world().get::<Children>(follow.0).unwrap().len(), 1);
        for (key, hint) in [
            (KeyCode::ArrowRight, "  follow  \\"),
            (KeyCode::Backslash, "unfollow  \\"),
        ] {
            crate::tests::tap(&mut app, &[key]);
            assert_eq!(app.world().get::<Text2d>(follow.0).unwrap().0, hint);
        }
        for (upper, lower) in [(cycle, export), (export, text), (text, sound)] {
            assert_eq!(upper.1.x, lower.1.x);
            assert!((upper.1.y - lower.1.y - step).abs() < 0.001);
        }
        let mut islands = app.world_mut().query::<(Entity, &Island)>();
        let papers = [
            Group::Export,
            Group::Text,
            Group::Zoom,
            Group::Pan,
            Group::Follow,
        ]
        .map(|group| {
            islands
                .iter(app.world())
                .find(|(_, island)| island.group == group && island.rectangle.is_some())
                .unwrap()
                .0
        });
        for (fullmap, hidden) in [(false, false), (true, false), (false, true), (false, false)] {
            app.world_mut().resource_mut::<MapState>().active = fullmap;
            app.world_mut()
                .resource_mut::<Preferences>()
                .controls_hidden = hidden;
            advance(&mut app, 0.0);
            let expected = if fullmap || hidden {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
            for (label, paper) in [export.0, text.0, zoom.0, pan.0, follow.0]
                .into_iter()
                .zip(papers)
            {
                assert_eq!(app.world().get::<Visibility>(label), Some(&expected));
                assert_eq!(
                    app.world()
                        .get::<Island>(paper)
                        .unwrap()
                        .rectangle
                        .is_some(),
                    expected == Visibility::Inherited,
                );
            }
        }
    }
}

#[test]
fn counter_ink_indicator_keeps_its_gap_and_only_hides_the_dot_when_ink_is_off() {
    for size in [
        Vec2::new(440.0, 320.0),
        Vec2::new(960.0, 640.0),
        Vec2::new(1280.0, 960.0),
    ] {
        for state in [0, 1] {
            let mut app = app(Mode::Canvas, size, state);
            let mut query = app.world_mut().query::<(Entity, &SceneNode)>();
            let pen = query
                .iter(app.world())
                .find(|(_, n)| matches!(n, SceneNode::PenLabel))
                .unwrap()
                .0;
            let counter = query
                .iter(app.world())
                .find(|(_, n)| matches!(n, SceneNode::Counter))
                .unwrap()
                .0;
            let indicator = app
                .world_mut()
                .query_filtered::<Entity, With<CounterInkIndicator>>()
                .single(app.world())
                .unwrap();
            let dot = app.world().get::<Children>(indicator).unwrap()[0];
            assert_eq!(
                *app.world().get::<Transform>(dot).unwrap(),
                Transform::from_xyz(0.0, 0.0, 1.0)
            );
            let mut cards = app
                .world_mut()
                .query::<(&Island, &MeshMaterial2d<ColorMaterial>)>();
            let mut card = |app: &App, group| {
                let handle = cards
                    .iter(app.world())
                    .find(|(island, _)| island.group == group)
                    .unwrap()
                    .1;
                app.world()
                    .resource::<Assets<ColorMaterial>>()
                    .get(&handle.0)
                    .unwrap()
                    .color
            };
            for draw in [true, false, true] {
                assert_eq!(app.world().get::<Text2d>(pen).unwrap().0, "' / ink");
                assert_eq!(app.world().get::<Text2d>(counter).unwrap().0, "1");
                let material = app
                    .world()
                    .get::<MeshMaterial2d<ColorMaterial>>(indicator)
                    .unwrap();
                assert_eq!(
                    app.world()
                        .resource::<Assets<ColorMaterial>>()
                        .get(&material.0)
                        .unwrap()
                        .color,
                    card(&app, Group::Counter)
                );
                assert_eq!(app.world().get::<TextColor>(counter).unwrap().0, crate::INK);
                assert_eq!(
                    *app.world().get::<Visibility>(indicator).unwrap(),
                    Visibility::Inherited
                );
                assert_eq!(
                    *app.world().get::<Visibility>(dot).unwrap(),
                    if draw {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    }
                );
                let transform = app.world().get::<Transform>(indicator).unwrap();
                let counter_center = app.world().get::<Transform>(counter).unwrap().translation;
                let scale = scene::ui_scale(size);
                // The fake glyph's top is (14 - 16 / 2) / 2 = 3 logical px
                // from the top of its text box, regardless of the atlas origin.
                let glyph_top = counter_center.y + (12.0 * 1.2 / 2.0 - 3.0) * scale;
                let card_top = counter_center.y + counter_box_size().y * scale / 2.0;
                assert!((transform.translation.x - counter_center.x).abs() < 0.001);
                let lower_edge = transform.translation.y - INK_INDICATOR_RADIUS * scale;
                assert!((lower_edge - card_top - (card_top - glyph_top)).abs() < 0.001);
                assert_eq!(transform.scale, Vec3::splat(scale));
                let material = app
                    .world()
                    .get::<MeshMaterial2d<ColorMaterial>>(dot)
                    .unwrap();
                assert_eq!(
                    app.world()
                        .resource::<Assets<ColorMaterial>>()
                        .get(&material.0)
                        .unwrap()
                        .color,
                    art::BODY_INK
                );
                crate::tests::tap(&mut app, &[KeyCode::Quote]);
            }
            crate::tests::tap(&mut app, &[KeyCode::Quote]);
            for fullmap in [false, true] {
                for hidden in [false, true] {
                    app.world_mut().resource_mut::<MapState>().active = fullmap;
                    app.world_mut()
                        .resource_mut::<Preferences>()
                        .controls_hidden = hidden;
                    advance(&mut app, 0.0);
                    let expected = if hidden || fullmap {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    };
                    assert_eq!(*app.world().get::<Visibility>(pen).unwrap(), expected);
                    assert_eq!(*app.world().get::<Visibility>(indicator).unwrap(), expected);
                }
            }
            app.world_mut().resource_mut::<MapState>().active = false;
            app.world_mut()
                .resource_mut::<Preferences>()
                .controls_hidden = false;
            advance(&mut app, 0.0);
            let layout = scene::FooterLayout::for_game(size, Some(app.world().resource::<Game>()));
            let pen_transform = *app.world().get::<Transform>(pen).unwrap();
            let camera = app.world().resource::<Motion>().pose(false).camera;
            assert!(
                (pen_transform.translation.truncate() - camera - layout.pen()).length() < 0.001
            );
            let link_to_tab = layout.link().y - layout.row(0).y;
            let sound_to_pen = layout.row(1).y - layout.pen().y;
            assert!(link_to_tab > 0.0);
            assert!((layout.pen().y - layout.link().y - link_to_tab).abs() < 0.001);
            assert!((sound_to_pen - link_to_tab).abs() < 0.001);
            let mut query = app.world_mut().query::<(&SceneNode, &Text2d, &Transform)>();
            for (node, text, transform) in query.iter(app.world()) {
                if matches!(node, SceneNode::SoundLabel) {
                    assert_eq!(text.0.find('/'), Some(2));
                    assert!((transform.translation.x - pen_transform.translation.x).abs() < 0.001);
                }
                if matches!(
                    node,
                    SceneNode::PenLabel
                        | SceneNode::LinkLabel
                        | SceneNode::ControlsLabel
                        | SceneNode::HubReturnLabel
                        | SceneNode::ClearInkLabel
                ) {
                    assert_eq!(
                        text.0.find('/'),
                        Some(
                            if matches!(node, SceneNode::PenLabel | SceneNode::LinkLabel) {
                                2
                            } else {
                                4
                            }
                        )
                    );
                    assert!((transform.translation.x - pen_transform.translation.x).abs() < 0.001);
                }
            }
            let mut query = app.world_mut().query::<&Island>();
            let row = query
                .iter(app.world())
                .find(|i| i.group == Group::Pen)
                .unwrap()
                .rectangle
                .unwrap();
            assert!(row.min.cmpgt(-size * 0.5).all());
            assert!(row.max.cmplt(size * 0.5).all());
            assert!(row.height() < 20.0 * scene::ui_scale(size));
            // Check measured text-plus-padding, not just nominal row slots.
            let scale = scene::ui_scale(size);
            let mut query = app.world_mut().query::<&Island>();
            let rows: Vec<_> = query
                .iter(app.world())
                .filter(|i| {
                    matches!(
                        i.group,
                        Group::Pen
                            | Group::Link
                            | Group::ClearInk
                            | Group::HubReturn
                            | Group::Controls
                            | Group::Sound
                            | Group::Export
                            | Group::Text
                            | Group::Hold
                            | Group::Cycle
                            | Group::EndCycle
                    )
                })
                .filter_map(|i| i.rectangle)
                .collect();
            for (index, rect) in rows.iter().enumerate() {
                assert!(rect.min.cmpgt(-size * 0.5).all());
                assert!(rect.max.y <= layout.menu_top());
                for other in &rows[index + 1..] {
                    let overlap = rect.intersect(*other).size();
                    assert!(overlap.x <= 0.001 || overlap.y <= 0.001);
                }
            }
            assert!(
                (app.world().get::<Transform>(pen).unwrap().scale.x - scale * layout.text_scale)
                    .abs()
                    < 0.001
            );
        }
    }
    for mode in [Mode::Hub, Mode::Journey, Mode::Level(0)] {
        let mut app = app(mode, Vec2::new(960.0, 640.0), 0);
        let mut q = app.world_mut().query::<(&SceneNode, &Visibility)>();
        assert!(
            q.iter(app.world())
                .filter(|(n, _)| matches!(n, SceneNode::PenLabel))
                .all(|(_, v)| *v == Visibility::Hidden)
        );
    }
}
