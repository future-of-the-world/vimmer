//! Fullmap-only ordered halo/ink emission. The legacy monolithic compositor in
//! minimap.rs remains the independent reference; admission and clipping agree.
use super::*;

pub(super) fn layers(
    grid: MapGrid,
    segments: &[(Vec2, Vec2)],
    rect: Rect,
    q: usize,
) -> ([Geometry; 2], CompactStrokeStats) {
    assert!(
        grid.view.width <= crate::map_view::JOURNEY_SAMPLE_COLUMNS
            && grid.view.height <= crate::map_view::JOURNEY_SAMPLE_ROWS
            && q <= crate::map_view::JOURNEY_SAMPLE_COLUMNS * crate::map_view::JOURNEY_SAMPLE_ROWS
    );
    assert!(
        segments.iter().filter(|(a, b)| a != b).count() <= 32 * q + 1,
        "finite sampled-lattice edge/tip bound (explicit dots are separate)"
    );
    let mut stats = CompactStrokeStats {
        input: segments.len(),
        ..default()
    };
    let width = grid.trace_width();
    let outer = width + TRACE_BORDER;
    if !grid.pitch.is_finite()
        || grid.pitch <= 0.0
        || rect.width() <= outer
        || rect.height() <= outer
    {
        stats.invalid_viewport = true;
        stats.clipped = segments.len();
        return (std::array::from_fn(|_| Geometry::default()), stats);
    }
    // Exactly the old global safe centerline rectangle, never an internal seam.
    let safe = Rect::from_corners(
        rect.min + Vec2::splat(outer * 0.5),
        rect.max - Vec2::splat(outer * 0.5),
    );
    let origin = grid.cell(grid.view.min);
    let mut clipped = Vec::with_capacity(segments.len());
    for &(a, b) in segments {
        if let Some((a, b)) = clip_segment(origin + a * grid.pitch, origin + b * grid.pitch, safe) {
            let direction = (b - a).try_normalize();
            if direction.is_some() {
                stats.strips += 1;
            } else {
                stats.circles += 1;
            }
            clipped.push((a, b, direction));
        } else {
            stats.clipped += 1;
        }
    }
    let mut output = std::array::from_fn(|_| Geometry {
        positions: Vec::with_capacity(segments.len() * 4 + 16),
        colors: Vec::with_capacity(segments.len() * 4 + 16),
        indices: Vec::with_capacity(segments.len() * 6 + 42),
        clip: None,
    });
    let circle: [Vec2; 16] =
        std::array::from_fn(|i| Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0));
    for (g, (width, color)) in output.iter_mut().zip([
        (outer, PAPER.to_linear().to_f32_array()),
        (width, art::BODY_INK.to_linear().to_f32_array()),
    ]) {
        let radius = width * 0.5;
        for &(a, b, direction) in &clipped {
            if let Some(direction) = direction {
                let along = direction * radius;
                let normal = direction.perp() * radius;
                compact_polygon(
                    g,
                    &[
                        a - along + normal,
                        a - along - normal,
                        b + along - normal,
                        b + along + normal,
                    ],
                    color,
                    rect,
                );
            } else {
                compact_polygon(g, &circle.map(|p| a + p * radius), color, rect);
            }
        }
    }
    assert_eq!(stats.input, stats.clipped + stats.strips + stats.circles);
    assert!(output.iter().map(|g| g.positions.len()).sum::<usize>() <= segments.len() * 40 + 40);
    (output, stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_grid_stamp_count_is_not_mistaken_for_lattice_edge_count() {
        let grid = MapGrid::new(
            View {
                min: [0, 0],
                width: 1,
                height: 1,
            },
            300.0,
        );
        let rect = Rect::from_corners(Vec2::splat(-140.0), Vec2::splat(140.0));
        let stamps: Vec<_> = (0..64)
            .map(|i| {
                let p = Vec2::splat(i as f32 / 10000.0);
                (p, p)
            })
            .collect();
        let (_, stats) = layers(grid, &stamps, rect, 1);
        let (_, reference) = compact_trace_sampled(grid, &stamps, rect, 1);
        assert_eq!(stats, reference);
        assert_eq!(stats.input, 64);
        assert_eq!(stats.strips, 0);
    }

    #[test]
    fn ordered_layers_exactly_reassemble_legacy_geometry_and_clipping() {
        for pitch in [1.5, 8.0, 16.0, 80.0] {
            for phase in [
                Vec2::ZERO,
                Vec2::new(0.5, 0.0),
                Vec2::new(0.0, 0.5),
                Vec2::splat(0.5),
            ] {
                let view = View {
                    min: [i64::MAX - 7, i64::MIN + 3],
                    width: 19,
                    height: 19,
                };
                let mut grid = MapGrid::new(view, 300.0);
                grid.pitch = pitch;
                grid.scroll = Vec2::new(0.137, -0.499);
                let rect = Rect::from_corners(Vec2::splat(-140.0), Vec2::splat(140.0));
                let segments = [
                    (Vec2::ZERO + phase, Vec2::ZERO + phase),
                    (Vec2::splat(-100.0) + phase, Vec2::splat(100.0) + phase),
                    (Vec2::new(0.0, 19.0) + phase, Vec2::new(19.0, 0.0) + phase),
                    (Vec2::new(3.0, 3.0) + phase, Vec2::new(3.001, 3.0) + phase),
                    (Vec2::splat(1000.0), Vec2::splat(1001.0)),
                ];
                let (reference, stats) = compact_trace_sampled(grid, &segments, rect, 441);
                let ([halo, ink], actual) = layers(grid, &segments, rect, 441);
                assert_eq!(stats, actual);
                let base = halo.positions.len() as u32;
                let positions: Vec<_> = halo.positions.into_iter().chain(ink.positions).collect();
                let colors: Vec<_> = halo.colors.into_iter().chain(ink.colors).collect();
                let indices: Vec<_> = halo
                    .indices
                    .into_iter()
                    .chain(ink.indices.into_iter().map(|i| i + base))
                    .collect();
                assert_eq!(positions, reference.positions);
                assert_eq!(colors, reference.colors);
                assert_eq!(indices, reference.indices);

                // The public tip is last in the legacy sample, but its paper
                // must still precede every settled stroke, not just its own ink.
                let (reference, _) = compact_trace_sampled(grid, &segments[..4], rect, 441);
                let ([sh, si], _) = layers(grid, &segments[..3], rect, 441);
                let ([th, ti], _) = layers(grid, &segments[3..4], rect, 441);
                let mut positions = Vec::new();
                let mut colors = Vec::new();
                let mut indices = Vec::new();
                for g in [sh, th, si, ti] {
                    let base = positions.len() as u32;
                    indices.extend(g.indices.into_iter().map(|i| i + base));
                    positions.extend(g.positions);
                    colors.extend(g.colors);
                }
                assert_eq!(positions, reference.positions);
                assert_eq!(colors, reference.colors);
                assert_eq!(indices, reference.indices);
            }
        }
    }
}
