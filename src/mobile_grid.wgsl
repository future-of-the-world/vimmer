#import bevy_sprite::{mesh2d_vertex_output::VertexOutput, mesh2d_view_bindings::view}
#ifdef TONEMAP_IN_SHADER
#import bevy_core_pipeline::tonemapping
#endif
#ifdef SRGB_OUTPUT
#import bevy_render::color_operations::linear_to_srgb
#endif
#ifdef OKLAB_OUTPUT
#import bevy_render::color_operations::linear_rgb_to_oklab
#endif

struct Grid {
    color: vec4<f32>,
    extent: vec4<f32>, // quad size xy, grid origin zw in local world units
    cell: f32,
};

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> grid: Grid;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let local = (mesh.uv - vec2(0.5)) * vec2(grid.extent.x, -grid.extent.y);
    let position = (local - grid.extent.zw) / grid.cell;
    let distance = abs(fract(position + vec2(0.5)) - vec2(0.5)) * grid.cell;
    let pixel = max(fwidth(local), vec2(0.0001));
    // Average each one-world-unit strip over a pixel. At crossings use the union,
    // as in the original silhouette, rather than blending two translucent lines.
    let coverage = clamp(vec2(0.5) + pixel * 0.5 - distance, vec2(0.0), min(pixel, vec2(1.0))) / pixel;
    let alpha = coverage.x + coverage.y - coverage.x * coverage.y;
    if alpha == 0.0 {
        discard;
    }
    var color = vec4(grid.color.rgb, grid.color.a * alpha);
#ifdef TONEMAP_IN_SHADER
    color = tonemapping::tone_mapping(color, view.color_grading);
#endif
#ifdef SRGB_OUTPUT
    color = vec4(linear_to_srgb(color.rgb), color.a);
#endif
#ifdef OKLAB_OUTPUT
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
#endif
    return color;
}
