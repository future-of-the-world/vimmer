//! A Doom frame is a temporary pen drawing: horizontal hatching on Vimmy's half-cell lattice.
//! Work stays bounded by the sample count, not by the window size or the user's ink history.
use crate::map_view::{MapPoint, Projection};
use bevy::prelude::*;
use neurodoom::{SCREENHEIGHT, SCREENWIDTH};
use std::ops::Range;

pub(super) struct Plot {
    segments: Vec<(Vec2, Vec2)>,
    first_mark: MapPoint,
    step: f32, // map cells between strokes/samples
    source_x: Vec<Range<usize>>,
    source_y: Vec<Range<usize>>,
    // Each distinct source bin is sampled once, even when enlarged. These
    // boundaries map the compact tones back to all original half-cell marks.
    x_edges: Vec<usize>,
    y_edges: Vec<usize>,
    weights: Vec<u8>,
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

fn edges(bins: &[Range<usize>]) -> Vec<usize> {
    (0..bins.len())
        .filter(|&i| i == 0 || bins[i] != bins[i - 1])
        .chain([bins.len()])
        .collect()
}

#[inline]
fn luminance(rgb: &[u8; 4]) -> u32 {
    54 * u32::from(rgb[0]) + 183 * u32::from(rgb[1]) + 19 * u32::from(rgb[2])
}

// Compare eight unsigned bytes at once. Setting each high bit before
// subtraction prevents a borrow from leaking into the adjacent sample.
// Where high bits differ they alone decide the comparison.
#[inline]
fn dark_lanes(tones: [u8; 8], threshold: u8) -> u64 {
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let values = u64::from_le_bytes(tones);
    let cutoff = u64::from(threshold & 127) * 0x0101_0101_0101_0101;
    let diff = (values | HIGH) - cutoff;
    let bright = if threshold < 128 {
        diff | values
    } else {
        diff & values
    };
    !bright & HIGH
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
        let source_x = source_bins(SCREENWIDTH, columns);
        let source_y = source_bins(SCREENHEIGHT, rows);
        let x_edges = edges(&source_x);
        let y_edges = edges(&source_y);
        let mut weights = Vec::new();
        for y in y_edges.windows(2) {
            for x in x_edges.windows(2) {
                weights.push(((x[1] - x[0]) * (y[1] - y[0])) as u8);
            }
        }
        Self {
            segments: Vec::new(),
            first_mark,
            step,
            source_x,
            source_y,
            x_edges,
            y_edges,
            tones: vec![0; weights.len()],
            weights,
        }
    }

    fn sample(&mut self, rgba: &[u8]) -> [u8; 4] {
        let pixels = rgba.as_chunks::<4>().0;
        let mut histogram = [0usize; 256];
        if self.source_x.len() >= SCREENWIDTH && self.source_y.len() >= SCREENHEIGHT {
            // The compact grid is exactly the native framebuffer in row order.
            // The input has one RGBA word per pixel. Compute four tones
            // independently before performing the dependent histogram updates.
            let blocks = pixels.as_chunks::<4>().0;
            let output = self.tones.as_chunks_mut::<4>().0;
            for ((block, tones), weights) in blocks
                .iter()
                .zip(output)
                .zip(self.weights.as_chunks::<4>().0)
            {
                let [a, b, c, d] = *block;
                let [a, b, c, d] = [
                    luminance(&a) >> 8,
                    luminance(&b) >> 8,
                    luminance(&c) >> 8,
                    luminance(&d) >> 8,
                ];
                *tones = [a as u8, b as u8, c as u8, d as u8];
                histogram[a as usize] += weights[0] as usize;
                histogram[b as usize] += weights[1] as usize;
                histogram[c as usize] += weights[2] as usize;
                histogram[d as usize] += weights[3] as usize;
            }
        } else {
            let width = self.x_edges.len() - 1;
            for (&y, (row, weights)) in self.y_edges.iter().zip(
                self.tones
                    .chunks_exact_mut(width)
                    .zip(self.weights.chunks_exact(width)),
            ) {
                let ys = &self.source_y[y];
                for (&x, (tone, &weight)) in self.x_edges.iter().zip(row.iter_mut().zip(weights)) {
                    let xs = &self.source_x[x];
                    let mut sum = 0u32;
                    for sy in ys.clone() {
                        let start = sy * SCREENWIDTH;
                        for rgb in &pixels[start + xs.start..start + xs.end] {
                            sum += luminance(rgb);
                        }
                    }
                    *tone = (sum / (256 * (xs.len() * ys.len()) as u32)) as u8;
                    histogram[*tone as usize] += usize::from(weight);
                }
            }
        }
        // A fixed photograph threshold turns dim Doom rooms into one black rectangle.
        // Stretch the useful tones, then vary hatch density across four rows.
        // A flat midtone becomes continuous pen lines, not a checker of pixels.
        let percentile = |percent: usize| {
            let count = (self.source_x.len() * self.source_y.len() * percent).div_ceil(100);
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

    // Emit centerlines in map cells. A zero-length run is a pen dot.
    pub fn draw(&mut self, rgba: &[u8], p: Projection) -> &[(Vec2, Vec2)] {
        self.segments.clear();
        let thresholds = self.sample(rgba);
        let origin = self.first_mark.relative(p.origin);
        let [lo, hi] = p.visible().map(|v| Vec2::new(v[0] as f32, v[1] as f32));
        for (ys, row) in self
            .y_edges
            .windows(2)
            .zip(self.tones.chunks_exact(self.x_edges.len() - 1))
        {
            for y in ys[0]..ys[1] {
                let y_pos = origin.y - y as f32 * self.step;
                if y_pos < lo.y || y_pos > hi.y {
                    continue;
                }
                let threshold = thresholds[y % 4];
                let mut start = None;
                let mut edge = |x: usize| {
                    if let Some(a) = start.take() {
                        let left = Vec2::new(origin.x + self.x_edges[a] as f32 * self.step, y_pos);
                        let right =
                            Vec2::new(origin.x + (self.x_edges[x] - 1) as f32 * self.step, y_pos);
                        if right.x >= lo.x && left.x <= hi.x {
                            self.segments.push((left, right));
                        }
                    } else {
                        start = Some(x);
                    }
                };
                let (blocks, tail) = row.as_chunks::<8>();
                let mut previous = 0;
                for (i, &block) in blocks.iter().enumerate() {
                    let dark = dark_lanes(block, threshold);
                    // Each change of tone opens or closes a horizontal stroke.
                    let mut changes = dark ^ ((dark << 8) | previous);
                    previous = dark >> 56;
                    while changes != 0 {
                        edge(i * 8 + changes.trailing_zeros() as usize / 8);
                        changes &= changes - 1;
                    }
                }
                let mut in_run = previous != 0;
                for (i, &tone) in tail.iter().enumerate() {
                    if (tone < threshold) != in_run {
                        edge(blocks.len() * 8 + i);
                        in_run = !in_run;
                    }
                }
                if in_run {
                    edge(row.len());
                }
            }
        }
        &self.segments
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
        let first = corner.relative(p.origin) + Vec2::new(0.5, -0.5);
        assert_eq!(plot.first_mark.relative(p.origin), first);
        let mut pixels = vec![255; SCREENWIDTH * SCREENHEIGHT * 4];
        for y in 0..2 {
            for x in 0..2 {
                let i = 4 * (plot.source_y[y].start * SCREENWIDTH + plot.source_x[x].start);
                pixels[i..i + 3].fill(0);
                let dot = first + Vec2::new(x as f32, -(y as f32));
                assert_eq!(plot.draw(&pixels, p), &[(dot, dot)]);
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
        assert_eq!(plot.step, 0.5);
        assert_eq!((plot.source_x.len(), plot.source_y.len()), (112, 84));
        assert_eq!((plot.first_mark.fraction * 2.0).fract(), Vec2::ZERO);
    }

    #[test]
    fn midtones_use_fewer_lines_than_shadows() {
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
        let origin = plot.first_mark.relative(p.origin);
        let step = plot.step;
        let middle = origin.x + plot.source_x.len() as f32 * step * 0.5;
        let lines = plot.draw(&pixels, p);
        for (row, &(a, b)) in lines.iter().enumerate().take(12).skip(8) {
            assert_eq!(a, origin - Vec2::Y * row as f32 * step);
            assert_eq!(a.y, b.y);
            assert_eq!(b.x > middle, row % 2 == 1);
        }
    }

    #[test]
    fn packed_comparisons_match_each_unsigned_byte() {
        for threshold in 0..=u8::MAX {
            for value in 0..=u8::MAX {
                let tones = [value, 0, 255, 127, 128, 255 - value, 1, value];
                assert_eq!(
                    dark_lanes(tones, threshold).to_le_bytes(),
                    tones.map(|t| if t < threshold { 128 } else { 0 })
                );
            }
        }
    }

    #[test]
    fn compact_sampling_matches_expanded_half_cell_marks() {
        let mut state = 1u32;
        let pixels: Vec<u8> = (0..SCREENWIDTH * SCREENHEIGHT * 4)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        let rgb = pixels.as_chunks::<4>().0;
        for height in [300., 510., 610., 840., 900.] {
            let p = Projection {
                content: Rect::from_center_size(Vec2::ZERO, Vec2::new(1600., height)),
                ..projection()
            };
            let mut plot = Plot::new(p);
            let mut tones = Vec::new();
            for ys in &plot.source_y {
                for xs in &plot.source_x {
                    let mut sum = 0;
                    for y in ys.clone() {
                        for x in xs.clone() {
                            sum += luminance(&rgb[y * SCREENWIDTH + x]);
                        }
                    }
                    tones.push((sum / (256 * (xs.len() * ys.len()) as u32)) as u8);
                }
            }
            let mut sorted = tones.clone();
            sorted.sort_unstable();
            let percentile = |pct: usize| sorted[(pct * sorted.len()).div_ceil(100) - 1] as u16;
            let lo = percentile(8).min(96);
            let hi = percentile(90).max(lo + 24);
            let expected: Vec<_> = tones
                .iter()
                .enumerate()
                .map(|(i, &t)| {
                    let weight = [1, 5, 3, 7][(i / plot.source_x.len()) % 4];
                    u16::from(t) < lo + (hi - lo) * weight / 8
                })
                .collect();
            let mut marks = vec![false; expected.len()];
            let origin = plot.first_mark.relative(p.origin);
            let step = plot.step;
            let width = plot.source_x.len();
            for &(a, b) in plot.draw(&pixels, p) {
                let row = ((origin.y - a.y) / step) as usize * width;
                let start = ((a.x - origin.x) / step) as usize;
                let end = ((b.x - origin.x) / step) as usize;
                marks[row + start..=row + end].fill(true);
            }
            assert!(marks == expected, "height {height}");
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
        let mut pixels = vec![255; SCREENWIDTH * SCREENHEIGHT * 4];
        assert!(plot.draw(&pixels, p).is_empty());
        for (i, px) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let dark = i % SCREENWIDTH < SCREENWIDTH / 2 && i / SCREENWIDTH < SCREENHEIGHT / 2;
            px[..3].fill(if dark { 24 } else { 64 });
        }
        let lines = plot.draw(&pixels, p);
        assert_eq!(lines.len(), 123);
        for &(a, b) in lines {
            assert_eq!(a.y, b.y);
            assert!(a.x < b.x && b.x <= 1.0 && b.y >= -1.0);
            for point in [a, b] {
                assert_eq!((point * 2.0).fract(), Vec2::ZERO);
            }
        }
        let first = lines[0].0;
        let mut shifted = p;
        shifted.origin[0] = shifted.origin[0].wrapping_add(5);
        assert_eq!(plot.draw(&pixels, shifted)[0].0, first - Vec2::X * 5.0);
        shifted.content = Rect::from_center_size(Vec2::ZERO, Vec2::splat(90.0));
        assert!(!plot.draw(&pixels, shifted).is_empty());
        pixels.fill(255);
        assert!(plot.draw(&pixels, p).is_empty());
    }
}
