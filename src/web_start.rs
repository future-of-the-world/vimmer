//! Delay URL playback independently of interactive clipboard input.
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
    sync::{Arc, OnceLock},
    time::Duration,
};

const STARTUP_DELAY: Duration = Duration::from_millis(500);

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

    pub(crate) fn install(self, app: &mut App) {
        app.sub_app_mut(RenderApp)
            .insert_resource(FirstCanvasFrame(self.first_frame.clone()))
            .add_systems(
                Render,
                mark_first_frame
                    .in_set(RenderSystems::Cleanup)
                    .run_if(resource_exists::<FirstCanvasFrame>),
            );
        app.insert_resource(self).add_systems(
            Update,
            play_startup_script
                .in_set(crate::CanvasSystems::Play)
                .after(buffer::input)
                .before(crate::drive)
                .run_if(resource_exists::<Self>),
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
        commands.remove_resource::<FirstCanvasFrame>();
    }
}

fn play_startup_script(
    mut commands: Commands,
    startup: Res<StartupScript>,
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
        || buffer.pending()
        || motion.replaying()
        || motion.moving()
        || motion.recording()
    {
        return;
    }
    buffer.paste(&startup.text);
    commands.remove_resource::<StartupScript>();
}
