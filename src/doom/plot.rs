//! A Doom frame is a temporary print: dark horizontal ink runs, and no geometry for paper.
//! Work stays bounded by the source frame, not by the window size or the user's ink history.
use crate::map_view::{MapPoint, Projection};
use bevy::prelude::*;
use neurodoom::{SCREENHEIGHT, SCREENWIDTH};

pub(super) struct Plot {
    top_left: MapPoint,
    step: f32, // map cells per ink sample
    columns: usize,
    rows: usize,
    x_edges: Vec<usize>,
    tones: Vec<u8>,
}

impl Plot {
    pub fn new(p: Projection) -> Self {
        // Fit a 4:3 print once, leaving some sheet around it. Use power-of-two
        // grid subdivisions so a close-up view can still show a legible image.
        // The footprint and grain are fixed in WORLD coordinates from here on.
        let quarter = 0.82 * (p.content.width() / 4.0).min(p.content.height() / 3.0) / p.pitch;
        const MAX_QUARTERS: usize = 60; // at most 240 x 180, below the source resolution
        let step = 2.0_f32.powf((quarter / MAX_QUARTERS as f32).log2().ceil());
        let n = ((quarter / step) as usize).clamp(1, MAX_QUARTERS);
        let (columns, rows) = (4 * n, 3 * n);
        let center = p.center_point();
        let top_left = MapPoint::new(
            center.cell,
            center.fraction.round()
                + Vec2::new(-((columns / 2) as f32), rows.div_ceil(2) as f32) * step,
        );
        Self {
            top_left,
            step,
            columns,
            rows,
            x_edges: (0..=columns).map(|x| x * SCREENWIDTH / columns).collect(),
            tones: vec![0; columns * rows],
        }
    }

    fn sample(&mut self, rgba: &[u8]) -> [u8; 4] {
        let pixels = rgba.as_chunks::<4>().0;
        let mut histogram = [0usize; 256];
        for (y, row) in self.tones.chunks_exact_mut(self.columns).enumerate() {
            let y0 = y * SCREENHEIGHT / self.rows;
            let y1 = (y + 1) * SCREENHEIGHT / self.rows;
            for (edges, tone) in self.x_edges.windows(2).zip(row) {
                let (x0, x1) = (edges[0], edges[1]);
                let mut sum = 0u32;
                for sy in y0..y1 {
                    let start = sy * SCREENWIDTH;
                    for rgb in &pixels[start + x0..start + x1] {
                        sum += 54 * u32::from(rgb[0])
                            + 183 * u32::from(rgb[1])
                            + 19 * u32::from(rgb[2]);
                    }
                }
                *tone = (sum / (256 * ((x1 - x0) * (y1 - y0)) as u32)) as u8;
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
        for (y, row) in self.tones.chunks_exact(self.columns).enumerate() {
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
    fn ink_spans_leave_light_pixels_empty_and_replace_the_previous_print() {
        let p = projection();
        let mut plot = Plot::new(p);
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
        assert_eq!(verts.len(), 6 * plot.rows.div_ceil(2));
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
