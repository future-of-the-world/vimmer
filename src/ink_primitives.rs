//! World-only opaque union. No sampling/history/state ownership.
//! Identical opaque, equal-depth primitives compose per MSAA sample; do not use
//! this for translucent ink, fullmap paper halos or a blending material.
use super::*;
use std::{collections::HashSet, sync::OnceLock};

struct Disc {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
}
fn disc() -> &'static Disc {
    static DISC: OnceLock<Disc> = OnceLock::new();
    DISC.get_or_init(|| {
        // Reuse the authored Lyon circle and the reference builder's exact
        // flattening tolerance. Never rotate/replace it with a regular polygon.
        let mut builder = Path::builder();
        builder.add_circle(point(0.0, 0.0), INK_RADIUS, Winding::Positive);
        let template = super::mesh(&builder.build(), Vec2::ZERO, false, None);
        Disc {
            positions: template
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap()
                .to_vec(),
            indices: match template.indices().unwrap() {
                Indices::U32(v) => v.clone(),
                Indices::U16(v) => v.iter().map(|&i| u32::from(i)).collect(),
            },
        }
    })
}

pub(super) fn ink_mesh(segments: &[(Vec2, Vec2)]) -> Mesh {
    let disc = disc();
    let mut seen = HashSet::with_capacity(segments.len());
    let mut endpoints = Vec::with_capacity(segments.len());
    for &(a, b) in segments {
        for p in [a, b] {
            // Exact local-coordinate identity only. Distinct fractional tips are
            // never rounded, snapped or merged; signed zero needs no coalescing.
            if seen.insert([p.x.to_bits(), p.y.to_bits()]) {
                endpoints.push(p);
            }
        }
    }
    let vertices = endpoints.len() * disc.positions.len() + segments.len() * 4;
    assert!(
        u32::try_from(vertices).is_ok(),
        "admitted world mesh index range"
    );
    let mut positions = Vec::with_capacity(vertices);
    let mut indices = Vec::with_capacity(endpoints.len() * disc.indices.len() + segments.len() * 6);
    for p in endpoints {
        let base = positions.len() as u32;
        positions.extend(
            disc.positions
                .iter()
                .map(|v| [v[0] + p.x, v[1] + p.y, v[2]]),
        );
        indices.extend(disc.indices.iter().map(|i| base + i));
    }
    for &(a, b) in segments {
        if let Some(direction) = (b - a).try_normalize() {
            let normal = Vec2::new(-direction.y, direction.x) * INK_RADIUS;
            let base = positions.len() as u32;
            positions
                .extend([a + normal, a - normal, b - normal, b + normal].map(|p| [p.x, p.y, 0.0]));
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
        }
    }
    let count = positions.len();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; count])
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; count])
    .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn covered(mesh: &Mesh, p: Vec2) -> bool {
        let points = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        let indices: Vec<_> = mesh.indices().unwrap().iter().collect();
        indices.as_chunks::<3>().0.iter().any(|triangle| {
            let [a, b, c] = [triangle[0], triangle[1], triangle[2]]
                .map(|i| Vec2::new(points[i][0], points[i][1]));
            if (b - a).perp_dot(c - a) == 0.0 {
                return false; // A degenerate triangle does not cover the entire plane.
            }
            let sides = [
                (b - a).perp_dot(p - a),
                (c - b).perp_dot(p - b),
                (a - c).perp_dot(p - c),
            ];
            sides.iter().all(|&n| n >= 0.0) || sides.iter().all(|&n| n <= 0.0)
        })
    }
    #[test]
    fn coverage_oracle_rejects_degenerate_triangles() {
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0]; 3])
        .with_inserted_indices(Indices::U32(vec![0, 1, 2]));
        assert!(!covered(&mesh, Vec2::splat(1000.0)));
    }

    #[test]
    fn primitive_geometry_matches_reference_coverage_across_phases_crossings_and_tips() {
        for phase in [
            Vec2::ZERO,
            Vec2::new(40.0, 0.0),
            Vec2::new(0.0, 40.0),
            Vec2::splat(40.0),
        ] {
            for fraction in [0.0, 0.001, 0.137, 0.5, 0.999, 1.0] {
                let p = phase + Vec2::new(3.125, -7.375);
                let segments = [
                    (p, p),
                    (p, p + Vec2::new(80.0 * fraction, 0.0)),
                    (p - Vec2::splat(40.0), p + Vec2::splat(40.0)),
                    (p + Vec2::new(-40.0, 40.0), p + Vec2::new(40.0, -40.0)),
                    (p - Vec2::Y * 80.0, p + Vec2::Y * 80.0),
                    (p + Vec2::X * 0.01, p - Vec2::X * 0.01),
                ];
                let reference = super::super::union_ink_mesh(&segments);
                let candidate = ink_mesh(&segments);
                for x in -32..=32 {
                    for y in -32..=32 {
                        let sample =
                            p + Vec2::new(x as f32 * 3.712 + 0.113, y as f32 * 3.712 + 0.217);
                        assert_eq!(
                            covered(&candidate, sample),
                            covered(&reference, sample),
                            "{phase:?}, {fraction}, {sample:?}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn world_ink_composition_uses_an_opaque_material() {
        let material = ColorMaterial::from(BODY_INK);
        assert!(matches!(
            material.alpha_mode,
            bevy::sprite_render::AlphaMode2d::Opaque
        ));
    }

    #[test]
    fn endpoint_deduplication_is_exact_and_payload_has_a_linear_bound() {
        let a = Vec2::ZERO;
        let b = Vec2::new(40.0, 40.0);
        let mesh = ink_mesh(&[(a, b), (b, a), (a, a)]);
        assert_eq!(mesh.count_vertices(), 2 * disc().positions.len() + 8);
        assert_eq!(mesh.indices().unwrap().len(), 2 * disc().indices.len() + 12);
        let tip = Vec2::new(f32::EPSILON, 0.0);
        let mesh = ink_mesh(&[(a, a), (tip, tip)]);
        assert_eq!(mesh.count_vertices(), 2 * disc().positions.len());
        for center in [Vec2::ZERO, Vec2::new(1000.125, -1000.375)] {
            let dot = ink_mesh(&[(center, center)]);
            let reference = super::super::union_ink_mesh(&[(center, center)]);
            for angle in 0..360 {
                let v = Vec2::from_angle(angle as f32 * std::f32::consts::TAU / 360.0);
                for radius in [29.9, 30.1] {
                    assert_eq!(
                        covered(&dot, center + v * radius),
                        covered(&reference, center + v * radius)
                    );
                }
            }
        }
    }
}
