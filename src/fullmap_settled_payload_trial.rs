//! Native app-world encoding trial; a prepared pair says nothing about GPU readiness.
use super::*;

const COLORS: [Color; 2] = [PAPER, art::BODY_INK];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Arm {
    Reference,
    Compact,
}

pub(super) struct Trial {
    pub(super) entities: [Entity; 2],
    white: Handle<ColorMaterial>,
    solid: [Handle<ColorMaterial>; 2],
    quarantined: bool,
    #[cfg(test)]
    pub(super) reject_ink_color: bool,
}

pub(super) struct PreparedPair {
    pub(super) arm: Arm,
    pub(super) meshes: [Mesh; 2],
    pub(super) materials: [Handle<ColorMaterial>; 2],
}

impl Trial {
    pub(super) fn new(
        entities: [Entity; 2],
        white: Handle<ColorMaterial>,
        materials: &mut Assets<ColorMaterial>,
    ) -> Self {
        Self {
            entities,
            white,
            solid: COLORS.map(|color| materials.add(ColorMaterial::from(color))),
            quarantined: false,
            #[cfg(test)]
            reject_ink_color: false,
        }
    }

    pub(super) fn arm(&self, mode: Mode, prefs: &Preferences) -> Arm {
        if mode == Mode::Palette && prefs.compact_settled_payload && !self.quarantined {
            Arm::Compact
        } else {
            Arm::Reference
        }
    }

    pub(super) fn prepare(&mut self, arm: Arm, mut geometry: [Geometry; 2]) -> PreparedPair {
        if arm == Arm::Compact {
            let expected = COLORS.map(|c| c.to_linear().to_f32_array());
            // Fault injection corrupts the candidate view only, not the fallback input.
            #[cfg(test)]
            let original_ink_color = self
                .reject_ink_color
                .then(|| geometry[1].colors.first_mut())
                .flatten()
                .map(|color| std::mem::replace(color, expected[0]));
            let encoded = encode(&mut geometry, expected);
            #[cfg(test)]
            if let Some(original) = original_ink_color {
                geometry[1].colors[0] = original;
            }
            match encoded {
                Some([halo, ink]) => {
                    let bind = |mesh: Option<Mesh>, i: usize| {
                        mesh.map_or_else(
                            || (nonempty(Geometry::default()), self.white.clone()),
                            |mesh| (mesh, self.solid[i].clone()),
                        )
                    };
                    let (halo, paper) = bind(halo, 0);
                    let (ink, body) = bind(ink, 1);
                    return PreparedPair {
                        arm,
                        meshes: [halo, ink],
                        materials: [paper, body],
                    };
                }
                None => {
                    self.quarantined = true;
                    error!(
                        "settled payload trial rejected: unexpected layer color or empty layout; quarantined, using reference pair"
                    );
                }
            }
        }
        self.reference(geometry)
    }

    fn reference(&self, geometry: [Geometry; 2]) -> PreparedPair {
        PreparedPair {
            arm: Arm::Reference,
            meshes: geometry.map(nonempty),
            materials: [self.white.clone(), self.white.clone()],
        }
    }
}

fn encode(geometry: &mut [Geometry; 2], expected: [[f32; 4]; 2]) -> Option<[Option<Mesh>; 2]> {
    if !geometry.iter().zip(expected).all(|(g, rgba)| {
        if g.positions.is_empty() {
            return g.colors.is_empty() && g.indices.is_empty();
        }
        let bits = rgba.map(f32::to_bits);
        g.colors.len() == g.positions.len()
            && !g.indices.is_empty()
            && g.colors.iter().all(|c| c.map(f32::to_bits) == bits)
    }) {
        return None;
    }
    Some(geometry.each_mut().map(|g| {
        (!g.positions.is_empty()).then(|| {
            Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, std::mem::take(&mut g.positions))
            .with_inserted_indices(Indices::U32(std::mem::take(&mut g.indices)))
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_encoder_preserves_independent_legacy_position_and_index_bytes() {
        let origin = [i64::MAX - 1, i64::MIN + 1];
        let mut grid = MapGrid::new(
            View {
                min: origin,
                width: 19,
                height: 19,
            },
            300.0,
        );
        grid.pitch = 16.0;
        grid.origin = Vec2::new(-152.0, 152.0);
        grid.scroll = Vec2::new(0.137, -0.499);
        let rect = Rect::from_corners(Vec2::splat(-130.0), Vec2::splat(140.0));
        let mut paths = crate::ink::Paths::default();
        paths.record(origin, [18, 18]); // Wrap through both signed-coordinate edges below.
        paths.record(crate::world::offset(origin, [0, 18]), [18, -18]);
        let shifted = Position {
            cell: crate::world::offset(origin, [9, 8]),
            half: [1, 1],
        };
        paths.record_exact(shifted, [5, 5], 1.0);
        // Two opposing retained partial tips on a separate, unfinished edge.
        let a = crate::world::offset(origin, [7, 8]);
        let b = crate::world::offset(a, [0, 1]);
        paths.record_progress(a, [0, 1], 0.2);
        paths.record_progress(b, [0, -1], 0.3);
        let mut segments = paths.segments(origin, [-10, 28, -10, 28]);
        for (a, b) in [
            (Vec2::new(7.0, 8.0), Vec2::new(7.0, 8.2)),
            (Vec2::new(7.0, 8.7), Vec2::new(7.0, 9.0)),
            (Vec2::new(9.5, 8.5), Vec2::new(10.5, 9.5)),
        ] {
            assert!(segments.contains(&(a, b)));
            let zero = grid.cell(origin);
            assert!(rect.contains(zero + a * grid.pitch));
            assert!(rect.contains(zero + b * grid.pitch));
        }
        segments.push((Vec2::new(-20.0, 9.25), Vec2::new(40.0, 9.25)));
        let (reference, stats) = compact_trace_sampled(grid, &segments, rect, 441);
        assert!(stats.strips > 0 && stats.clipped > 0);
        let expected = [PAPER, art::BODY_INK].map(|c| c.to_linear().to_f32_array());
        let split = reference.colors.partition_point(|c| *c == expected[0]);
        assert!(split > 0 && split < reference.positions.len());
        let index_split = reference.indices.partition_point(|i| (*i as usize) < split);
        let (mut layers, _) = map_ink::layers(grid, &segments, rect, 441);
        let [Some(halo), Some(ink)] = encode(&mut layers, expected).unwrap() else {
            panic!("two nonempty layers")
        };
        for (mesh, vertices, indices, base) in [
            (
                halo,
                &reference.positions[..split],
                &reference.indices[..index_split],
                0,
            ),
            (
                ink,
                &reference.positions[split..],
                &reference.indices[index_split..],
                split as u32,
            ),
        ] {
            let position_bytes: Vec<u8> = vertices
                .iter()
                .flatten()
                .flat_map(|v| v.to_ne_bytes())
                .collect();
            let index_bytes: Vec<u8> = indices
                .iter()
                .flat_map(|i| (i - base).to_ne_bytes())
                .collect();
            assert_eq!(mesh.primitive_topology(), PrimitiveTopology::TriangleList);
            assert_eq!(mesh.attributes().count(), 1);
            let positions = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap();
            assert!(matches!(
                positions,
                bevy::mesh::VertexAttributeValues::Float32x3(_)
            ));
            assert_eq!(positions.get_bytes(), position_bytes);
            let Some(Indices::U32(actual)) = mesh.indices() else {
                panic!("U32 indices")
            };
            assert_eq!(
                actual
                    .iter()
                    .flat_map(|i| i.to_ne_bytes())
                    .collect::<Vec<_>>(),
                index_bytes
            );
        }
    }

    #[test]
    fn compact_encoder_keeps_empty_slots_and_rejects_bad_second_layer_before_taking_first() {
        let expected = COLORS.map(|c| c.to_linear().to_f32_array());
        let mut layers = std::array::from_fn(|_| Geometry::default());
        assert!(matches!(encode(&mut layers, expected), Some([None, None])));
        layers[0].square(Vec2::ZERO, 1.0, PAPER);
        layers[1].square(Vec2::ZERO, 1.0, art::BODY_INK);
        let [halo, ink] = &mut layers;
        let before = (halo.positions.clone(), halo.indices.clone());
        ink.colors[0] = expected[0];
        assert!(encode(&mut layers, expected).is_none());
        assert_eq!(layers[0].positions, before.0);
        assert_eq!(layers[0].indices, before.1);
        assert_eq!(layers[1].colors[0], expected[0]);
        layers[1] = Geometry::default();
        layers[1].colors.push(expected[1]);
        assert!(encode(&mut layers, expected).is_none());
        layers[1].colors.clear();
        assert!(matches!(
            encode(&mut layers, expected),
            Some([Some(_), None])
        ));
    }
}
