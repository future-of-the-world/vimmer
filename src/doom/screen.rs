//! The full-map viewport, on an exclusive layer of the existing canvas camera.
use super::Session;
use crate::map_view::{self, MapScene};
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    text::FontSize,
    window::PrimaryWindow,
};
use neurodoom::{SCREENHEIGHT, SCREENWIDTH};

const LAYER: RenderLayers = RenderLayers::layer(1);

#[derive(Component)]
pub(super) struct Frame;

#[derive(Component)]
pub(super) enum Label {
    Title,
    Controls,
    Menu,
}

pub(super) struct Screen {
    root: Entity,
    camera: Entity,
    previous_layers: Option<RenderLayers>,
    image: Handle<Image>,
}

impl Screen {
    pub fn new(
        commands: &mut Commands,
        images: &mut Assets<Image>,
        camera: Entity,
        previous_layers: Option<&RenderLayers>,
        pixels: &[u8],
    ) -> Self {
        let mut image = Image::new(
            Extent3d {
                width: SCREENWIDTH as u32,
                height: SCREENHEIGHT as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels.to_vec(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        image.sampler = ImageSampler::nearest();
        let image = images.add(image);
        commands.entity(camera).insert(LAYER);
        let root = commands
            .spawn((ChildOf(camera), Transform::default(), Visibility::Inherited))
            .id();
        commands.spawn((
            ChildOf(root),
            LAYER,
            Frame,
            Sprite::from_image(image.clone()),
        ));
        for (label, color, font_size) in [
            (Label::Title, crate::INK, 15.0),
            (Label::Controls, crate::INK, 12.0),
            (Label::Menu, Color::WHITE, 16.0),
        ] {
            commands.spawn((
                ChildOf(root),
                LAYER,
                label,
                Text2d::default(),
                TextColor(color),
                TextFont {
                    font_size: FontSize::Px(font_size),
                    ..default()
                },
                TextLayout::justify(Justify::Center),
            ));
        }
        Self {
            root,
            camera,
            previous_layers: previous_layers.cloned(),
            image,
        }
    }

    pub fn upload(&self, images: &mut Assets<Image>, pixels: &[u8]) {
        images
            .get_mut(&self.image)
            .expect("live session image")
            .data
            .as_mut()
            .expect("CPU framebuffer")
            .copy_from_slice(pixels);
    }

    pub fn close(&self, commands: &mut Commands, images: &mut Assets<Image>) {
        commands.entity(self.root).despawn();
        images.remove(self.image.id());
        let mut camera = commands.entity(self.camera);
        if let Some(layers) = &self.previous_layers {
            camera.insert(layers.clone());
        } else {
            camera.remove::<RenderLayers>();
        }
    }
}

pub(super) fn paint(
    session: Res<Session>,
    window: Single<&Window, With<PrimaryWindow>>,
    frame: Single<(&mut Sprite, &mut Transform), With<Frame>>,
    mut labels: Query<(&Label, &mut Text2d, &mut Transform), Without<Frame>>,
) {
    let size = Vec2::new(window.width(), window.height());
    let rect = map_view::layout(size, Some(MapScene::Palette { revision: 0 }));
    // Doom's 320x200 pixels were displayed at 4:3. Letterbox rather than distort on resize.
    let aspect = Vec2::new(4.0, 3.0);
    let (mut sprite, mut transform) = frame.into_inner();
    sprite.custom_size = Some(aspect * (rect.size() / aspect).min_element().max(0.0));
    transform.translation = rect.center().extend(0.0);
    let menu = if session.play.finished {
        "Phase 1 complete\n\nR  /  play again\nShift+Esc  /  return to canvas"
    } else if session.paused {
        "Paused\n\nEsc  /  resume\nR  /  restart level\nL  /  licenses in console\nShift+Esc  /  return to canvas"
    } else if session.play.dead() {
        "R  /  restart level"
    } else {
        ""
    };
    sprite.color = if menu.is_empty() {
        Color::WHITE
    } else {
        Color::srgb(0.32, 0.32, 0.32)
    };
    for (label, mut text, mut transform) in &mut labels {
        let title;
        let (caption, position) = match label {
            Label::Title => {
                title = format!("Vimmy  /  Freedoom: Phase 1  /  {}", session.play.map_name);
                (title.as_str(), Vec2::Y * (size.y * 0.5 + rect.max.y) * 0.5)
            }
            Label::Controls => {
                let caption = if size.x < 700.0 {
                    "WASD move   Left/Right turn   Space fire   E use\n1-8 weapon   Esc menu   Shift+Esc return"
                } else {
                    "WASD move   Left/Right turn   Space fire   E use   1-8 weapon   Esc menu   Shift+Esc return"
                };
                (caption, Vec2::Y * (rect.min.y - size.y * 0.5) * 0.5)
            }
            Label::Menu => (menu, rect.center()),
        };
        if text.0 != caption {
            text.0 = caption.into();
        }
        transform.translation = position.extend(1.0);
        transform.scale = Vec3::splat((size.x / 380.0).clamp(0.4, 1.0));
    }
}
