//! A Doom frame is a temporary print: dark horizontal ink runs, and no geometry for paper.
//! Work stays bounded by the source frame, not by the window size or the user's ink history.
use crate::map_view::{MapPoint, Projection};
use bevy::prelude::*;
use neurodoom::{SCREENHEIGHT, SCREENWIDTH};
use std::ops::Range;

pub(super) struct Plot {
    top_left: MapPoint,
    step: f32, // map cells per ink sample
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
        // Four independent samples of the original Doom frame per former square,
        // not four copies of its tone. Bound the per-frame mesh work at 480 x 360
        // samples regardless of viewport size or display scale.
        let (columns, rows) = (2 * columns, 2 * rows);
        Self {
            top_left,
            step: step * 0.5,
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
        // Stretch the useful tones, then use a stationary 2x2 screen for the mid-tones.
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
        [1, 5, 7, 3].map(|weight| (lo + (hi - lo) * weight / 8) as u8)
    }

    pub fn draw(&mut self, rgba: &[u8], p: Projection, vertices: &mut Vec<[f32; 3]>) {
        let thresholds = self.sample(rgba);
        vertices.clear();
        let origin = p.project(self.top_left.relative(p.origin));
        let pitch = self.step * p.pitch;
        let clip = p.content;
        for (y, row) in self.tones.chunks_exact(self.source_x.len()).enumerate() {
            let top = origin.y - y as f32 * pitch;
            let (bottom, top) = ((top - pitch).max(clip.min.y), top.min(clip.max.y));
            if bottom >= top {
                continue;
            }
            let mut start = None;
            for (x, dark) in row
                .iter()
                .enumerate()
                .map(|(x, &tone)| tone < thresholds[(y % 2) * 2 + x % 2])
                .chain([false])
                .enumerate()
            {
                match (start, dark) {
                    (None, true) => start = Some(x),
                    (Some(a), false) => {
                        let left = (origin.x + a as f32 * pitch).max(clip.min.x);
                        let right = (origin.x + x as f32 * pitch).min(clip.max.x);
                        if left < right {
                            let (a, b, c, d) = (
                                [left, bottom, 0.0],
                                [right, bottom, 0.0],
                                [right, top, 0.0],
                                [left, top, 0.0],
                            );
                            vertices.extend([a, b, c, a, c, d]);
                        }
                        start = None;
                    }
                    _ => (),
                }
            }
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
    fn each_fine_cell_in_a_former_two_by_two_mark_samples_the_doom_frame() {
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
        let origin = p.project(corner.relative(p.origin));
        let mut pixels = vec![255; SCREENWIDTH * SCREENHEIGHT * 4];
        let mut verts = Vec::new();
        for y in 0..2 {
            for x in 0..2 {
                let i = 4 * (y * SCREENWIDTH + x);
                pixels[i..i + 3].fill(0);
                plot.draw(&pixels, p, &mut verts);
                assert_eq!(verts.len(), 6, "one ink square and no paper geometry");
                let top_left = origin + Vec2::new(x as f32, -(y as f32)) * p.pitch;
                assert_eq!(
                    verts[0],
                    (top_left - Vec2::Y * p.pitch).extend(0.0).to_array()
                );
                assert_eq!(
                    verts[2],
                    (top_left + Vec2::X * p.pitch).extend(0.0).to_array()
                );
                pixels[i..i + 3].fill(255);
            }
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
        plot.draw(&pixels, p, &mut verts);
        assert!(verts.is_empty());
        // The whole room is dim; only its darker top-left quadrant should leave
        // marks. Paper is the absence of triangles, not a light-colored material.
        for (i, px) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let dark = i % SCREENWIDTH < SCREENWIDTH / 2 && i / SCREENWIDTH < SCREENHEIGHT / 2;
            px[..3].fill(if dark { 24 } else { 64 });
        }
        plot.draw(&pixels, p, &mut verts);
        assert_eq!(verts.len(), 6 * plot.source_y.len().div_ceil(2));
        assert!(verts.iter().all(|p| p[0] <= 4.0 && p[1] >= -4.0));
        let first = Vec2::from_array([verts[0][0], verts[0][1]]);
        let mut shifted = p;
        shifted.origin[0] = shifted.origin[0].wrapping_add(5);
        plot.draw(&pixels, shifted, &mut verts);
        assert_eq!(
            Vec2::new(verts[0][0], verts[0][1]),
            first - Vec2::X * 5.0 * p.pitch
        );
        shifted.content = Rect::from_center_size(Vec2::ZERO, Vec2::splat(90.0));
        plot.draw(&pixels, shifted, &mut verts);
        assert!(!verts.is_empty());
        assert!(
            verts
                .iter()
                .all(|v| shifted.content.contains(Vec2::new(v[0], v[1])))
        );
        pixels.fill(255);
        plot.draw(&pixels, p, &mut verts);
        assert!(verts.is_empty());
    }
}
