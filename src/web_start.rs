//! Detect the first Canvas frame and delay URL playback independently of input.
use crate::{
    buffer::{self, TextBuffer},
    motion::Motion,
};
use bevy::{
    camera::NormalizedRenderTarget,
    platform::time::Instant,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        camera::ExtractedCamera,
        view::{ViewTarget, window::ExtractedWindows},
    },
    window::PrimaryWindow,
};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

static AUDIO_READY: AtomicBool = AtomicBool::new(true);

#[wasm_bindgen::prelude::wasm_bindgen]
pub fn set_startup_audio_ready(ready: bool) {
    AUDIO_READY.store(ready, Ordering::Relaxed);
    if ready {
        crate::web_pacing::wake();
    }
}

// The page keeps its start prompt visible while URL playback waits for audio.
pub(crate) fn waiting_for_audio() -> bool {
    !AUDIO_READY.load(Ordering::Relaxed)
}

const STARTUP_DELAY: Duration = Duration::from_millis(500);
static CANVAS_HAS_FRAME: AtomicBool = AtomicBool::new(false);

#[wasm_bindgen::prelude::wasm_bindgen]
pub fn canvas_has_frame() -> bool {
    CANVAS_HAS_FRAME.load(Ordering::Relaxed)
}

#[derive(Resource)]
pub(crate) struct StartupScript {
    text: String,
    first_frame: Arc<OnceLock<Instant>>,
}

#[derive(Resource)]
struct FirstCanvasFrame(Arc<OnceLock<Instant>>);

impl StartupScript {
    pub(crate) fn new(text: String) -> Option<Self> {
        if text.is_empty() || text.len() > crate::command::MAX_TEXT_BYTES {
            return None;
        }
        Some(Self {
            text,
            first_frame: Arc::default(),
        })
    }
}

pub(crate) fn install(app: &mut App, startup: Option<StartupScript>) {
    CANVAS_HAS_FRAME.store(false, Ordering::Relaxed);
    let frame = startup
        .as_ref()
        .map_or_else(Arc::default, |script| script.first_frame.clone());
    app.sub_app_mut(RenderApp)
        .insert_resource(FirstCanvasFrame(frame))
        .add_systems(
            Render,
            mark_first_frame
                .in_set(RenderSystems::Cleanup)
                .run_if(resource_exists::<FirstCanvasFrame>),
        );
    // Both URL playback and an interactive text drawing launch a complete script.
    app.add_systems(
        Update,
        remember_launch
            .after(crate::game::update)
            .in_set(crate::CanvasSystems::Play),
    );
    if let Some(startup) = startup {
        app.insert_resource(startup).add_systems(
            Update,
            play_startup_script
                .in_set(crate::CanvasSystems::Play)
                .after(buffer::input)
                .before(crate::drive)
                .run_if(resource_exists::<StartupScript>),
        );
    }
}

fn mark_first_frame(
    mut commands: Commands,
    frame: Res<FirstCanvasFrame>,
    windows: Res<ExtractedWindows>,
    views: Query<(&ViewTarget, &ExtractedCamera)>,
) {
    let Some(window) = windows.primary.and_then(|primary| windows.get(&primary)) else {
        return;
    };
    // In Cleanup, the renderer has submitted the view and taken its swapchain
    // texture for presentation. Don't count an initial blank surface commit.
    if window.swap_chain_texture_view.is_some() && window.swap_chain_texture.is_none()
        && views.iter().any(|(view, camera)| view.needs_present() && matches!(
            camera.target, Some(NormalizedRenderTarget::Window(target)) if target.entity() == window.entity
        ))
    {
        let _ = frame.0.set(Instant::now());
        CANVAS_HAS_FRAME.store(true, Ordering::Relaxed);
        commands.remove_resource::<FirstCanvasFrame>();
    }
}

fn play_startup_script(
    mut commands: Commands,
    mut startup: ResMut<StartupScript>,
    mut buffer: ResMut<TextBuffer>,
    motion: Res<Motion>,
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
) {
    if window.focused && !crate::input::gameplay_modified(&keys) && keys.just_pressed(KeyCode::KeyC)
    {
        commands.remove_resource::<StartupScript>();
        return;
    }
    if startup
        .first_frame
        .get()
        .is_none_or(|first| first.elapsed() < STARTUP_DELAY)
        || waiting_for_audio()
        || buffer.pending()
        || motion.replaying()
        || motion.moving()
        || motion.recording()
    {
        return;
    }
    buffer.launch(std::mem::take(&mut startup.text));
    commands.remove_resource::<StartupScript>();
}

// Commit the original text only on completion, including after hidden-tab catch-up.
// Subsequent manual moves continue to replace last_move in the ordinary way.
fn remember_launch(mut buffer: ResMut<TextBuffer>, mut motion: ResMut<Motion>) {
    if buffer.has_launch_source()
        && let Some(source) = buffer.completed_launch(&motion)
    {
        motion.remember_launch(source);
    }
}
