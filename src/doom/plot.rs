//! A Doom frame is a temporary pen drawing: horizontal hatching on Vimmy's half-cell lattice.
//! Work stays bounded by the sample count, not by the window size or the user's ink history.
use crate::{
    art::INK_RADIUS,
    map_view::{MapPoint, Projection},
    minimap::clip_polygon,
    motion::CELL,
};
use bevy::prelude::*;
use neurodoom::{SCREENHEIGHT, SCREENWIDTH};
use std::ops::Range;

pub(super) struct Plot {
    top_left: MapPoint,
    footprint: Vec2, // unchanged 4:3 print area in map cells
    first_mark: MapPoint,
    step: f32, // map cells between strokes/samples
    source_x: Vec<Range<usize>>,
    source_y: Vec<Range<usize>>,
    tones: Vec<u8>,
}

// Average the source pixels in each bin when reducing an axis. When the ink
// lattice is finer than the native frame, sample the nearest source pixel at
// the bin center. Every bin is nonempty, including on mixed-scale axes.
fn source_bins(source: usize, samples: usize) -> Vec<Range<usize>> {
    (0..samples)
        .map(|i| {
            if samples <= source {
                i * source / samples..(i + 1) * source / samples
            } else {
                let center = (2 * i + 1) * source / (2 * samples);
                center..center + 1
            }
        })
        .collect()
}

impl Plot {
    pub fn new(p: Projection) -> Self {
        // Fit and anchor the same 4:3 print in world coordinates. Quantize its
        // footprint before choosing the finer ink lattice, including on odd rows.
        let quarter = 0.82 * (p.content.width() / 4.0).min(p.content.height() / 3.0) / p.pitch;
        const MAX_QUARTERS: usize = 60;
        let step = 2.0_f32.powf((quarter / MAX_QUARTERS as f32).log2().ceil());
        let n = ((quarter / step) as usize).clamp(1, MAX_QUARTERS);
        let (columns, rows) = (4 * n, 3 * n);
        let center = p.center_point();
        let top_left = MapPoint::new(
            center.cell,
            center.fraction.round()
                + Vec2::new(-((columns / 2) as f32), rows.div_ceil(2) as f32) * step,
        );
        let footprint = Vec2::new(columns as f32, rows as f32) * step;
        // Keep independent fine samples where possible, but never use a step
        // smaller than Vimmy can move. Still at most 480 x 360 samples.
        let step = (step * 0.5).max(0.5);
        let columns = ((footprint.x / step) as usize).max(1);
        let rows = ((footprint.y / step) as usize).max(1);
        let first = top_left.shifted(Vec2::new(step, -step) * 0.5);
        let first_mark = MapPoint::new(first.cell, (first.fraction * 2.0).round() * 0.5);
        Self {
            top_left,
            footprint,
            first_mark,
            step,
            source_x: source_bins(SCREENWIDTH, columns),
            source_y: source_bins(SCREENHEIGHT, rows),
            tones: vec![0; columns * rows],
        }
    }

    fn sample(&mut self, rgba: &[u8]) -> [u8; 4] {
        let pixels = rgba.as_chunks::<4>().0;
        let mut histogram = [0usize; 256];
        for (ys, row) in self
            .source_y
            .iter()
            .zip(self.tones.chunks_exact_mut(self.source_x.len()))
        {
            for (xs, tone) in self.source_x.iter().zip(row) {
                let mut sum = 0u32;
                for sy in ys.clone() {
                    let start = sy * SCREENWIDTH;
                    for rgb in &pixels[start + xs.start..start + xs.end] {
                        sum += 54 * u32::from(rgb[0])
                            + 183 * u32::from(rgb[1])
                            + 19 * u32::from(rgb[2]);
                    }
                }
                *tone = (sum / (256 * (xs.len() * ys.len()) as u32)) as u8;
                histogram[usize::from(*tone)] += 1;
            }
        }
        // A fixed photograph threshold turns dim Doom rooms into one black rectangle.
        // Stretch the useful tones, then vary hatch density across four rows.
        // A flat midtone becomes continuous pen lines, not a checker of pixels.
        let percentile = |percent: usize| {
            let count = (self.tones.len() * percent).div_ceil(100);
            let mut total = 0;
            histogram
                .iter()
                .position(|&n| {
                    total += n;
                    total >= count
                })
                .unwrap() as u16
        };
        let lo = percentile(8).min(96);
        let hi = percentile(90).max(lo + 24);
        [1, 5, 3, 7].map(|weight| (lo + (hi - lo) * weight / 8) as u8)
    }

    pub fn draw(
        &mut self,
        rgba: &[u8],
        p: Projection,
        vertices: &mut Vec<[f32; 3]>,
        indices: &mut Vec<u32>,
    ) {
        vertices.clear();
        indices.clear();
        let corner = p.project(self.top_left.relative(p.origin));
        let clip = Rect {
            min: Vec2::new(corner.x, corner.y - self.footprint.y * p.pitch).max(p.content.min),
            max: Vec2::new(corner.x + self.footprint.x * p.pitch, corner.y).min(p.content.max),
        };
        if clip.min.cmpge(clip.max).any() {
            return;
        }
        let thresholds = self.sample(rgba);
        let origin = p.project(self.first_mark.relative(p.origin));
        let pitch = self.step * p.pitch;
        // The same width-to-step ratio as Vimmy's pen: leave visible paper
        // between rows, even in shadow. No background or paper-colored halo.
        let radius = pitch * (INK_RADIUS / CELL);
        for (y, row) in self.tones.chunks_exact(self.source_x.len()).enumerate() {
            let y_pos = origin.y - y as f32 * pitch;
            if y_pos + radius <= clip.min.y || y_pos - radius >= clip.max.y {
                continue;
            }
            let mut start = None;
            for (x, dark) in row
                .iter()
                .map(|&tone| tone < thresholds[y % thresholds.len()])
                .chain([false])
                .enumerate()
            {
                match (start, dark) {
                    (None, true) => start = Some(x),
                    (Some(a), false) => {
                        let left = Vec2::new(origin.x + a as f32 * pitch, y_pos);
                        let right = Vec2::new(origin.x + (x - 1) as f32 * pitch, y_pos);
                        stroke(left, right, radius, clip, vertices, indices);
                        start = None;
                    }
                    _ => (),
                }
            }
        }
    }
}

// One small convex capsule per run, or a round pen dot for an isolated sample.
// Only strokes that cross an edge need polygon clipping or an allocation.
fn stroke(
    a: Vec2,
    b: Vec2,
    r: f32,
    clip: Rect,
    vertices: &mut Vec<[f32; 3]>,
    indices: &mut Vec<u32>,
) {
    let min = a - Vec2::splat(r);
    let max = b + Vec2::splat(r);
    if min.cmpge(clip.max).any() || max.cmple(clip.min).any() {
        return;
    }
    let s = r * std::f32::consts::FRAC_1_SQRT_2;
    let cap = [
        Vec2::new(0.0, -r),
        Vec2::new(s, -s),
        Vec2::new(r, 0.0),
        Vec2::new(s, s),
        Vec2::new(0.0, r),
    ];
    let mut points = [Vec2::ZERO; 10];
    for (point, offset) in points[..5].iter_mut().zip(cap) {
        *point = b + offset;
    }
    // A dot shares the top and bottom vertices of both caps.
    let other = if a == b { &cap[1..4] } else { &cap[..] };
    for (point, &offset) in points[5..].iter_mut().zip(other) {
        *point = a - offset;
    }
    let points = &points[..5 + other.len()];
    let mut clipped;
    let points = if clip.contains(min) && clip.contains(max) {
        points
    } else {
        clipped = clip_polygon(points, clip);
        // Keep interpolated edge vertices inside even after floating-point rounding.
        for point in &mut clipped {
            *point = point.clamp(clip.min, clip.max);
        }
        &clipped
    };
    if points.len() >= 3 {
        let base = vertices.len() as u32;
        vertices.extend(points.iter().map(|p| [p.x, p.y, 0.0]));
        for i in 1..points.len() as u32 - 1 {
            indices.extend([base, base + i, base + i + 1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projection() -> Projection {
        Projection {
            origin: [i64::MAX, i64::MIN],
            center: Vec2::new(0.5, 0.0),
            pitch: 4.0,
            content: Rect::from_center_size(Vec2::ZERO, Vec2::new(800., 600.)),
            dimensions: None,
        }
    }

    #[test]
    fn wide_sheets_keep_independent_samples_as_round_grid_aligned_dots() {
        // A wide Retina canvas like the reference: the print occupies 240 x 180
        // world cells. Previously, one tone covered two cells in each direction.
        let p = Projection {
            content: Rect::from_center_size(Vec2::ZERO, Vec2::new(1680.0, 900.0)),
            ..projection()
        };
        let mut plot = Plot::new(p);
        assert_eq!(plot.step, 1.0);
        assert_eq!((plot.source_x.len(), plot.source_y.len()), (240, 180));
        let center = p.center_point();
        let corner = MapPoint::new(
            center.cell,
            center.fraction.round() + Vec2::new(-120.0, 90.0),
        );
        assert_eq!(plot.top_left, corner);
        assert_eq!(plot.footprint, Vec2::new(240.0, 180.0));
        let first = corner.relative(p.origin) + Vec2::new(0.5, -0.5);
        assert_eq!(plot.first_mark.relative(p.origin), first);
        let mut pixels = vec![255; SCREENWIDTH * SCREENHEIGHT * 4];
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        for y in 0..2 {
            for x in 0..2 {
                let i = 4 * (plot.source_y[y].start * SCREENWIDTH + plot.source_x[x].start);
                pixels[i..i + 3].fill(0);
                plot.draw(&pixels, p, &mut verts, &mut indices);
                assert_eq!(verts.len(), 8, "one round pen dot and no paper geometry");
                assert_eq!(indices.len(), 18);
                let dot = p.project(first + Vec2::new(x as f32, -(y as f32)));
                let r = p.pitch * INK_RADIUS / CELL;
                for v in &verts {
                    assert!((Vec2::new(v[0], v[1]).distance(dot) - r).abs() < 0.0001);
                }
                pixels[i..i + 3].fill(255);
            }
        }
    }

    #[test]
    fn narrow_sheets_use_no_sub_half_cell_strokes_and_keep_the_same_footprint() {
        let p = Projection {
            content: Rect::from_center_size(Vec2::ZERO, Vec2::new(300.0, 205.0)),
            center: Vec2::new(0.137, 0.782),
            ..projection()
        };
        let plot = Plot::new(p);
        assert_eq!(plot.footprint, Vec2::new(56.0, 42.0));
        assert_eq!(plot.step, 0.5);
        assert_eq!((plot.source_x.len(), plot.source_y.len()), (112, 84));
        assert_eq!((plot.first_mark.fraction * 2.0).fract(), Vec2::ZERO);
    }

    #[test]
    fn consecutive_samples_form_one_rounded_stroke() {
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        stroke(
            Vec2::ZERO,
            Vec2::new(4.0, 0.0),
            0.75,
            Rect::from_center_size(Vec2::ZERO, Vec2::splat(20.0)),
            &mut verts,
            &mut indices,
        );
        assert_eq!(verts.len(), 10);
        assert_eq!(indices.len(), 24);
        assert_eq!(verts[2], [4.75, 0.0, 0.0]);
        assert_eq!(verts[7], [-0.75, 0.0, 0.0]);
        assert!(verts.iter().all(|v| v[1].abs() <= 0.75));
    }

    #[test]
    fn midtones_use_fewer_lines_and_shadows_leave_paper_between_strokes() {
        let p = projection();
        let mut plot = Plot::new(p);
        let mut pixels = vec![255; SCREENWIDTH * SCREENHEIGHT * 4];
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = i % SCREENWIDTH;
            pixel[..3].fill(if x < SCREENWIDTH / 4 {
                0
            } else if x < 3 * SCREENWIDTH / 4 {
                128
            } else {
                255
            });
        }
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        plot.draw(&pixels, p, &mut verts, &mut indices);
        let origin = p.project(plot.first_mark.relative(p.origin));
        let pitch = plot.step * p.pitch;
        let middle = origin.x + plot.footprint.x * p.pitch * 0.5;
        for row in 8..12 {
            let y = origin.y - row as f32 * pitch;
            let ends_in_midtone = verts
                .iter()
                .any(|v| v[0] > middle && (v[1] - y).abs() < pitch * 0.5);
            assert_eq!(ends_in_midtone, row % 2 == 1);
            let paper = y - pitch * 0.5;
            assert!(indices.as_chunks::<3>().0.iter().all(|triangle| {
                let ys = triangle.map(|i| verts[i as usize][1]);
                ys.iter().all(|&y| y < paper) || ys.iter().all(|&y| y > paper)
            }));
        }
    }

    #[test]
    fn bins_cover_native_pixels_when_reducing_or_enlarging_an_axis() {
        assert_eq!(source_bins(5, 3), [0..1, 1..3, 3..5]);
        assert_eq!(source_bins(3, 3), [0..1, 1..2, 2..3]);
        assert_eq!(source_bins(3, 5), [0..1, 0..1, 1..2, 2..3, 2..3]);
    }

    #[test]
    fn ink_spans_leave_light_pixels_empty_and_replace_the_previous_print() {
        let p = projection();
        let mut plot = Plot::new(p);
        // Preserve the original 164 x 123 cell footprint, including the extra
        // half-cell of top clearance from centering an odd number of rows.
        assert_eq!(plot.step, 0.5);
        assert_eq!((plot.source_x.len(), plot.source_y.len()), (328, 246));
        assert_eq!(plot.top_left.relative(p.origin), Vec2::new(-81.0, 62.0));
        let mut pixels = vec![255; SCREENWIDTH * SCREENHEIGHT * 4];
        let mut verts = vec![[42.; 3]];
        let mut indices = vec![0, 0, 0];
        plot.draw(&pixels, p, &mut verts, &mut indices);
        assert!(verts.is_empty());
        assert!(indices.is_empty());
        // The whole room is dim; only its darker top-left quadrant should leave
        // marks. Paper is the absence of triangles, not a light-colored material.
        for (i, px) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let dark = i % SCREENWIDTH < SCREENWIDTH / 2 && i / SCREENWIDTH < SCREENHEIGHT / 2;
            px[..3].fill(if dark { 24 } else { 64 });
        }
        plot.draw(&pixels, p, &mut verts, &mut indices);
        assert!(verts.len() >= 8 * plot.source_y.len().div_ceil(2));
        assert!(verts.len() <= 10 * plot.source_y.len().div_ceil(2) + 2);
        assert!(verts.iter().all(|p| p[0] <= 4.0 && p[1] >= -4.0));
        let first = Vec2::from_array([verts[0][0], verts[0][1]]);
        let mut shifted = p;
        shifted.origin[0] = shifted.origin[0].wrapping_add(5);
        plot.draw(&pixels, shifted, &mut verts, &mut indices);
        assert_eq!(
            Vec2::new(verts[0][0], verts[0][1]),
            first - Vec2::X * 5.0 * p.pitch
        );
        shifted.content = Rect::from_center_size(Vec2::ZERO, Vec2::splat(90.0));
        plot.draw(&pixels, shifted, &mut verts, &mut indices);
        assert!(!verts.is_empty());
        assert!(
            verts
                .iter()
                .all(|v| shifted.content.contains(Vec2::new(v[0], v[1])))
        );
        pixels.fill(255);
        plot.draw(&pixels, p, &mut verts, &mut indices);
        assert!(verts.is_empty());
        assert!(indices.is_empty());
    }
}
