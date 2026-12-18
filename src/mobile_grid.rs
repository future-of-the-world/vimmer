//! A bounded, camera-relative grid quad for wide Canvas views.
use crate::{GridPlane, art, motion::CELL};
use bevy::{
    asset::embedded_asset,
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
    sprite_render::{AlphaMode2d, Material2d, Material2dPlugin},
};

#[derive(Asset, AsBindGroup, Clone, TypePath)]
pub(super) struct GridMaterial {
    #[uniform(0)]
    color: LinearRgba,
    #[uniform(0)]
    extent: Vec4,
    #[uniform(0)]
    cell: f32,
}

impl Material2d for GridMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://vimmer/mobile_grid.wgsl".into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "mobile_grid.wgsl");
    app.add_plugins(Material2dPlugin::<GridMaterial>::default());
}

// Keep the existing mesh available for device comparisons and as a manual fallback.
#[cfg(target_arch = "wasm32")]
fn force_mesh() -> bool {
    let location = js_sys::Reflect::get(&js_sys::global(), &"location".into());
    location
        .and_then(|location| js_sys::Reflect::get(&location, &"search".into()))
        .ok()
        .and_then(|search| search.as_string())
        .is_some_and(|search| {
            search
                .trim_start_matches('?')
                .split('&')
                .any(|p| p == "grid=mesh")
        })
}

pub(super) fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<GridMaterial>,
    parent: Entity,
) -> Option<Handle<GridMaterial>> {
    #[cfg(target_arch = "wasm32")]
    if force_mesh() {
        return None;
    }
    let material = materials.add(GridMaterial {
        color: art::GRID_COLOR.to_linear(),
        extent: Vec4::ZERO,
        cell: CELL,
    });
    commands.spawn((
        GridPlane::Quad,
        Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
        MeshMaterial2d(material.clone()),
        ChildOf(parent),
        Transform::default(),
        Visibility::Hidden,
    ));
    Some(material)
}

pub(super) fn fit(
    transform: &mut Transform,
    materials: &mut Assets<GridMaterial>,
    material: &Handle<GridMaterial>,
    anchor: Vec2,
    view_size: Vec2,
) {
    // The anchor is at most half a cell from the camera on either axis. Keeping it
    // cell-aligned preserves phase and keeps fragment coordinates near the origin.
    let size = view_size + Vec2::splat(2.0 * CELL);
    if transform.translation.truncate() != anchor {
        transform.translation = anchor.extend(0.0);
    }
    if transform.scale.truncate() != size {
        transform.scale = size.extend(1.0);
        materials
            .get_mut(material)
            .expect("grid material exists")
            .extent = size.extend(art::GRID_OFFSET.x).extend(art::GRID_OFFSET.y);
    }
}
