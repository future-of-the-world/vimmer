//! Direct VMA rasterization. Match the SVG view box, drawing order and
//! tiny-skia 0.12 coverage exactly: the importer verifies every decoded pixel.
use super::SIZE;
use crate::ink_svg::{BODY_RGB, CELL, INK_RADIUS};
use image::RgbaImage;
use resvg::tiny_skia::{
    ColorU8, FillRule, LineCap, Paint, Path, PathBuilder, Pixmap, PixmapMut, Point, Stroke,
    Transform,
};
use vimmer_script::Stroke as Segment;

#[path = "ink_spans.rs"]
mod spans;

const RADIUS: f32 = INK_RADIUS / CELL;
const SIDE: usize = SIZE as usize;

pub(super) fn render(strokes: &[Segment]) -> Option<RgbaImage> {
    let origin = strokes.first()?.start;
    let (mut lo, mut hi) = (origin, origin);
    let mut dots = 0;
    let mut horizontal = true;
    for s in strokes {
        dots += usize::from(s.is_dot());
        horizontal &= s.delta[1] == 0;
        for p in [s.start, s.end()] {
            for i in 0..2 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
    }
    let extent = |i: usize| (hi[i] - lo[i]) as f32 * 0.5 + 2. * RADIUS;
    let (w, h) = (extent(0), extent(1));
    let scale = SIZE as f32 / w.max(h);
    let center = |v| (SIZE as f32 - v * scale) * 0.5;
    let local = |p: [i64; 2]| {
        Point::from_xy(
            (p[0] - origin[0]) as f32 * 0.5,
            (origin[1] - p[1]) as f32 * 0.5,
        )
    };
    let corner = local([lo[0], hi[1]]);
    let transform = Transform::from_row(scale, 0., 0., scale, center(w), center(h)).pre_concat(
        Transform::from_translate(RADIUS - corner.x, RADIUS - corner.y),
    );
    let width = 2. * RADIUS * scale;
    let mut pixmap = Pixmap::new(SIZE, SIZE)?;
    let mut paint = Paint::default();
    let [r, g, b] = BODY_RGB;
    paint.set_color_rgba8(r, g, b, 255);
    // ink_svg groups all the circles before the single stroked path.
    if dots != 0 {
        let points = strokes
            .iter()
            .filter(|s| s.is_dot())
            .map(|s| local(s.start));
        if dots >= 128 && width <= 12. {
            spans::dots(points, transform, &paint, &mut pixmap)?;
        } else if dots >= 128 && width <= 32. {
            dense_dots(points, transform, &paint, &mut pixmap.as_mut())?;
        } else {
            for p in points {
                pixmap.fill_path(&circle(p)?, &paint, FillRule::Winding, transform, None);
            }
        }
    }
    if dots != strokes.len() {
        let lines = strokes
            .iter()
            .filter(|s| !s.is_dot())
            .map(|s| (local(s.start), local(s.end())));
        if width < 1. {
            hairlines(lines, width, transform, &mut pixmap.as_mut())?;
        } else {
            let mut builder = PathBuilder::new();
            for (a, b) in lines {
                builder.move_to(a.x, a.y);
                builder.line_to(b.x, b.y);
            }
            let path = builder.finish()?;
            let style = Stroke {
                width: 2. * RADIUS,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            if width <= 8.
                && let Some(coverage) =
                    spans::coverage(&path, &style, transform, &paint, horizontal)
            {
                let mut ink = coverage_colors();
                if dots == 0 {
                    // With no underlying dots there are only 256 possible
                    // colors. Demultiply the palette instead of every pixel.
                    for color in &mut ink {
                        demultiply(color);
                    }
                    let mut pixels = pixmap.take();
                    for (dst, alpha) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(coverage) {
                        *dst = ink[alpha as usize];
                    }
                    return RgbaImage::from_raw(SIZE, SIZE, pixels);
                }
                for (dst, alpha) in pixmap
                    .data_mut()
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(coverage)
                {
                    if alpha != 0 {
                        composite(dst, u32::from(alpha), &ink);
                    }
                }
            } else {
                pixmap.stroke_path(&path, &paint, &style, transform, None);
            }
        }
    }
    Some(rgba(pixmap))
}

// usvg converts each quarter of our circle into one cubic. Use the same
// tangent length (4/3 * tan(pi/8)) and round the control points only once.
fn circle_arm() -> f64 {
    f64::from(RADIUS) * 4. / 3. * (std::f64::consts::SQRT_2 - 1.)
}

fn circle(Point { x, y }: Point) -> Option<Path> {
    let mut path = PathBuilder::new();
    let arm = circle_arm();
    let (x0, x1) = ((f64::from(x) - arm) as f32, (f64::from(x) + arm) as f32);
    let (y0, y1) = ((f64::from(y) - arm) as f32, (f64::from(y) + arm) as f32);
    path.move_to(x + RADIUS, y);
    path.cubic_to(x + RADIUS, y1, x1, y + RADIUS, x, y + RADIUS);
    path.cubic_to(x0, y + RADIUS, x - RADIUS, y1, x - RADIUS, y);
    path.cubic_to(x - RADIUS, y0, x0, y - RADIUS, x, y - RADIUS);
    path.cubic_to(x1, y - RADIUS, x + RADIUS, y0, x + RADIUS, y);
    path.close();
    path.finish()
}

fn demultiply(p: &mut [u8; 4]) {
    if matches!(p[3], 1..=254) {
        let alpha = f64::from(p[3]) / 255.;
        for channel in &mut p[..3] {
            *channel = (f64::from(*channel) / alpha + 0.5) as u8;
        }
    }
}

fn rgba(pixmap: Pixmap) -> RgbaImage {
    // Reuse the raster buffer. Transparent and opaque pixels already have
    // straight RGBA values; match tiny-skia's f64 demultiply for edge pixels.
    let mut pixels = pixmap.take();
    for p in pixels.as_chunks_mut::<4>().0 {
        demultiply(p);
    }
    RgbaImage::from_raw(SIZE, SIZE, pixels).unwrap()
}

// Use tiny-skia's same 4x4 sample grid, but skip its general RGBA shader
// pipeline per span. Resolve and blend one circle at a time: overlapping
// dots must retain the original draw order and per-layer rounding.
fn dense_dots(
    dots: impl Iterator<Item = Point>,
    transform: Transform,
    paint: &Paint<'_>,
    pixmap: &mut PixmapMut<'_>,
) -> Option<()> {
    let mut mask = resvg::tiny_skia::Mask::new(SIZE * 4, SIZE * 4)?;
    let ink = coverage_colors();
    let stride = SIZE as usize;
    for dot in dots {
        let path = circle(dot)?.transform(transform)?;
        let bounds = path.bounds();
        // The two scan converters round clip bounds differently. Keep
        // edge dots on the original antialiased path.
        if bounds.left() < 0.25
            || bounds.top() < 0.25
            || bounds.right() > SIZE as f32 - 0.25
            || bounds.bottom() > SIZE as f32 - 0.25
        {
            pixmap.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
            continue;
        }
        mask.fill_path(
            &path,
            FillRule::Winding,
            false,
            Transform::from_scale(4., 4.),
        );
        // The scan converter rounds outwards. Clear the same padded box
        // while reading it so the next dot can reuse the mask.
        let range =
            |lo: f32, hi: f32| (lo as usize).saturating_sub(1)..(hi as usize + 2).min(stride);
        let xs = range(bounds.left(), bounds.right());
        for y in range(bounds.top(), bounds.bottom()) {
            for x in xs.clone() {
                let mut samples = 0;
                let mut last = 0;
                for row in 4 * y..4 * y + 4 {
                    let start = (row * stride + x) * 4;
                    let group = &mut mask.data_mut()[start..start + 4];
                    // Each sample is either 0 or 255.
                    last = u32::from_le_bytes(group.try_into().unwrap()).count_ones() / 8;
                    samples += last;
                    group.fill(0);
                }
                if samples == 0 {
                    continue;
                }
                // A full last sub-row contributes 63 rather than 64 in
                // tiny-skia's SuperBlitter, even for partially covered pixels.
                let coverage = samples * 16 - u32::from(last == 4);
                let start = (y * stride + x) * 4;
                composite(&mut pixmap.data_mut()[start..start + 4], coverage, &ink);
            }
        }
    }
    Some(())
}

fn coverage_colors() -> [[u8; 4]; 256] {
    let [r, g, b] = BODY_RGB;
    std::array::from_fn(|i| [r, g, b, 255].map(|v| mul(v, i as u8)))
}

// The antialiased fill blends before rounding, unlike subpixel hairlines.
fn composite(pixel: &mut [u8], coverage: u32, ink: &[[u8; 4]; 256]) {
    if pixel[3] == 0 {
        pixel.copy_from_slice(&ink[coverage as usize]);
        return;
    }
    let [r, g, b] = BODY_RGB;
    for (dst, src) in pixel.iter_mut().zip([r, g, b, 255u8]) {
        let value = u32::from(*dst) * (255 - coverage) + u32::from(src) * coverage;
        *dst = ((value + 255) >> 8) as u8;
    }
}

fn hairlines(
    lines: impl Iterator<Item = (Point, Point)>,
    width: f32,
    transform: Transform,
    pixmap: &mut PixmapMut<'_>,
) -> Option<()> {
    let [r, g, b] = BODY_RGB;
    let alpha = ((255 * (width * 256.) as u32) >> 8) as u8;
    if alpha == 0 {
        return Some(());
    }
    let color = ColorU8::from_rgba(r, g, b, alpha).premultiply();
    let ink = [color.red(), color.green(), color.blue(), alpha];
    let colors = std::array::from_fn(|a| ink.map(|c| mul(c, a as u8)));
    let mut canvas = Canvas {
        pixels: pixmap.data_mut(),
        colors,
    };
    for (mut a, mut b) in lines {
        transform.map_point(&mut a);
        transform.map_point(&mut b);
        // Round caps extend by the area of a semicircle of radius 1/2.
        let extend = |p: &mut Point, other: Point| {
            let mut t = *p - other;
            if !t.normalize() {
                return None;
            }
            p.x += t.x * std::f32::consts::FRAC_PI_8;
            p.y += t.y * std::f32::consts::FRAC_PI_8;
            Some(())
        };
        if a.y == b.y && a.x < b.x {
            a.x -= std::f32::consts::FRAC_PI_8;
            b.x += std::f32::consts::FRAC_PI_8;
        } else {
            extend(&mut a, b)?;
            extend(&mut b, a)?;
        }
        let fixed = |p: Point| [(p.x * 64.) as i32, (p.y * 64.) as i32];
        canvas.line(fixed(a), fixed(b));
    }
    Some(())
}

fn mul(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 255) >> 8) as u8
}

// Multiply alternating channels in parallel. Each 16-bit lane fits the
// product and rounding bias without a carry into its neighbour.
#[inline]
fn over(dst: &mut [u8; 4], src: [u8; 4]) {
    let pixel = u32::from_le_bytes(*dst);
    if pixel == 0 {
        *dst = src;
        return;
    }
    let mask = 0x00ff00ff;
    let inverse = 255 - u32::from(src[3]);
    let pair = |p: u32| ((((p & mask) * inverse) + mask) >> 8) & mask;
    let under = pair(pixel) | (pair(pixel >> 8) << 8);
    *dst = u32::from_le_bytes(src).wrapping_add(under).to_le_bytes();
}

struct Canvas<'a> {
    pixels: &'a mut [u8],
    colors: [[u8; 4]; 256],
}

impl Canvas<'_> {
    #[inline(always)]
    fn blend(&mut self, x: i32, y: i32, coverage: i32) {
        if x as u32 >= SIZE || y as u32 >= SIZE {
            return;
        }
        let src = self.colors[coverage as usize];
        let offset = (y as usize * SIZE as usize + x as usize) * 4;
        let dst = &mut self.pixels[offset..offset + 4];
        for i in 0..4 {
            dst[i] = src[i] + mul(dst[i], 255 - src[3]);
        }
    }

    // Interior pixels share the same two source colors along a scanline.
    fn horizontal(&mut self, left: i32, right: i32, y: i32) {
        let row = (y + 32) >> 6;
        let fraction = ((y + 32) & 63) * 4;
        let left = left.max(0);
        let right = right.min(SIZE as i32 * 64);
        if left >= right {
            return;
        }
        let first = left as usize >> 6;
        let last = (right - 1) as usize >> 6;
        for (j, alpha) in [(row - 1, 255 - fraction), (row, fraction)] {
            if j as u32 >= SIZE || alpha == 0 {
                continue;
            }
            let start = j as usize * SIDE;
            let pixels = &mut self.pixels.as_chunks_mut::<4>().0[start + first..=start + last];
            let color = |weight: i32| self.colors[((alpha * weight) >> 6) as usize];
            if first == last {
                over(&mut pixels[0], color(right - left));
                continue;
            }
            let (head, rest) = pixels.split_first_mut().unwrap();
            let (tail, middle) = rest.split_last_mut().unwrap();
            over(head, color(64 - (left & 63)));
            over(tail, color(1 + ((right - 1) & 63)));
            let src = self.colors[alpha as usize];
            for pixel in middle {
                over(pixel, src)
            }
        }
    }

    // Coordinates use 6 fractional bits, slopes use 16. Splitting at 511
    // pixels keeps the slope numerator in i32 and matches endpoint rounding.
    fn line(&mut self, a: [i32; 2], b: [i32; 2]) {
        let dx = (b[0] - a[0]).abs();
        let dy = (b[1] - a[1]).abs();
        if dx.max(dy) > 511 * 64 {
            let mid = std::array::from_fn(|i| (a[i] >> 1) + (b[i] >> 1));
            self.line(a, mid);
            self.line(mid, b);
            return;
        }
        if dx == 0 && dy == 0 {
            return;
        }
        if dy == 0 && a[0] < b[0] {
            self.horizontal(a[0], b[0], a[1]);
            return;
        }
        let axis = usize::from(dy >= dx);
        let (a, b) = if a[axis] < b[axis] { (a, b) } else { (b, a) };
        let (start, end) = (a[axis], b[axis]);
        let slope = ((b[1 - axis] - a[1 - axis]) << 16) / (end - start);
        let mut pos = (a[1 - axis] << 10) + ((slope * (32 - (start & 63)) + 32) >> 6) + 32768;
        // Each major-axis pixel contributes to two adjacent pixels.
        for i in (start >> 6)..((end + 63) >> 6) {
            pos = pos.max(0);
            let j = pos >> 16;
            let fraction = (pos >> 8) & 255;
            let weight = end.min((i + 1) * 64) - start.max(i * 64);
            let lo = ((255 - fraction) * weight) >> 6;
            let hi = (fraction * weight) >> 6;
            if axis == 0 {
                let y = if slope == 0 { j } else { j.max(1) };
                self.blend(i, y - 1, lo);
                self.blend(i, y, hi);
            } else if slope == 0 {
                self.blend(j, i, hi);
                self.blend((j - 1).max(0), i, lo);
            } else {
                let x = j.max(1);
                self.blend(x - 1, i, lo);
                self.blend(x, i, hi);
            }
            pos += slope;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing_image::{drawing_svg, raster, webp};
    use vimmer_script::{Stroke, encode_strokes};

    fn compare(strokes: &[Stroke]) {
        let bytes = encode_strokes(strokes);
        let reference = raster(&drawing_svg(&bytes).unwrap()).unwrap();
        let direct = render(strokes).expect("direct path");
        assert!(
            reference == direct,
            "raster differs for {} strokes",
            strokes.len()
        );
        let encoded = webp(&bytes).unwrap();
        assert_eq!(
            crate::drawing_image::extract(&encoded).unwrap(),
            Some(bytes.as_slice())
        );
    }

    #[test]
    fn matches_svg_with_crossings_dots_clipping_and_fractional_caps() {
        for span in [767, 1024, 16384, 200000] {
            let strokes = [
                Stroke {
                    start: [0, 0],
                    delta: [span, span],
                },
                Stroke {
                    start: [0, span],
                    delta: [span, -span],
                },
                Stroke {
                    start: [0, 1],
                    delta: [0, span - 2],
                },
                Stroke {
                    start: [0, 2],
                    delta: [span, 0],
                },
                Stroke {
                    start: [3, 7],
                    delta: [0, 0],
                },
                Stroke {
                    start: [64, 9],
                    delta: [1, 2],
                },
                Stroke {
                    start: [65, 5],
                    delta: [17, span - 5],
                },
            ];
            compare(&strokes);
        }
    }

    #[test]
    fn horizontal_spans_match_across_the_pixel_width_boundary() {
        // With the round caps, 766 and 767 half-cells straddle a 1px stroke.
        for extent in [95, 127, 256, 511, 766, 767, 1024, 4095] {
            let mut strokes = vec![Stroke {
                start: [0, 0],
                delta: [extent, 0],
            }];
            for y in 1..=64 {
                for x in (0..extent - 10).step_by(13) {
                    strokes.push(Stroke {
                        start: [x, y],
                        delta: [1 + (x + y) % 10, 0],
                    });
                }
            }
            strokes.push(Stroke {
                start: [32, 32],
                delta: [0, 0],
            });
            compare(&strokes);
        }
    }

    #[test]
    fn clipped_outline_keeps_subpixel_rounding_on_other_rows() {
        // At this scale the first cap extends to 512.00006. Rounding just
        // that cap instead of clipping the path changes pixel (450, 38).
        compare(&[
            Stroke {
                start: [0, 0],
                delta: [443, 0],
            },
            Stroke {
                start: [391, 410],
                delta: [14, 0],
            },
            Stroke {
                start: [443, 443],
                delta: [0, 0],
            },
        ]);
    }

    #[test]
    fn translated_and_reversed_spans_keep_their_ink_bounds() {
        compare(&[
            Stroke {
                start: [-37, 40],
                delta: [300, 0],
            },
            Stroke {
                start: [103, 42],
                delta: [-123, 0],
            },
            Stroke {
                start: [-19, 42],
                delta: [20, 0],
            },
        ]);
    }

    #[test]
    fn dense_overlapping_dots_match_with_and_without_lines() {
        let mut strokes: Vec<_> = (0..1024)
            .map(|i| Stroke {
                start: [i / 32, i % 32],
                delta: [0, 0],
            })
            .collect();
        for delta in [[0, 0], [23, 12]] {
            strokes[0].delta = delta;
            compare(&strokes);
        }
    }

    #[test]
    fn dot_crossing_the_256px_boundary_retains_its_last_sample() {
        // The extra Y extremum in this dot contributes alpha 16 at (324,256).
        let mut strokes: Vec<_> = (0..128)
            .map(|x| Stroke {
                start: [x, 0],
                delta: [0, 0],
            })
            .collect();
        for start in [[251, 262], [363, 523]] {
            strokes.push(Stroke {
                start,
                delta: [0, 0],
            });
        }
        compare(&strokes);
    }

    #[test]
    fn dense_dot_and_mixed_caps_match_across_fast_path_boundaries() {
        for extent in [62, 63, 94, 95, 512, 766, 767, 8192] {
            let mut strokes: Vec<_> = (0..256)
                .map(|i| Stroke {
                    start: [i % 16 * extent / 16, i / 16 * extent / 16],
                    delta: [0, 0],
                })
                .collect();
            strokes.push(Stroke {
                start: [extent, extent],
                delta: [0, 0],
            });
            compare(&strokes);
            strokes.push(Stroke {
                start: [extent, 0],
                delta: [-extent, extent],
            });
            strokes.push(Stroke {
                start: [0, 0],
                delta: [extent, extent / 2],
            });
            compare(&strokes);
        }
    }

    #[test]
    fn horizontal_union_matches_with_bridging_caps_and_unsorted_input() {
        let mut strokes = vec![];
        for x in (0..500).step_by(5) {
            for y in [0, 1, 2, 4] {
                strokes.push(Stroke {
                    start: [x, y],
                    delta: [4, 0],
                });
            }
        }
        compare(&strokes);
        strokes.reverse();
        compare(&strokes);
    }

    #[test]
    fn dense_dots_at_the_image_boundary_keep_clip_rounding() {
        let mut strokes: Vec<_> = (0..128)
            .map(|x| Stroke {
                start: [x, 0],
                delta: [0, 0],
            })
            .collect();
        strokes.push(Stroke {
            start: [359, 359],
            delta: [0, 0],
        });
        compare(&strokes);
    }

    #[test]
    fn webp_matches_svg_for_reversed_and_negative_desktop_strokes() {
        compare(&[
            Stroke {
                start: [50, 20],
                delta: [-1024, -800],
            },
            Stroke {
                start: [-60, -30],
                delta: [0, -900],
            },
            Stroke {
                start: [-32, -40],
                delta: [0, 0],
            },
        ]);
    }

    #[test]
    fn wide_strokes_and_dots_match_the_reference_renderer() {
        for delta in [[0, 0], [10, 10]] {
            compare(&[Stroke {
                start: [0, 0],
                delta,
            }]);
        }
    }
}

// Coverage math here and in ink_spans.rs adapted from tiny-skia's
// scan/hairline_aa.rs, scan/path_aa.rs and edge.rs, and tiny-skia-path's
// stroker.rs and path_geometry.rs.
// Copyright 2011 The Android Open Source Project
// Copyright (c) 2011 Google Inc. All rights reserved.
// Copyright (c) 2020 Yevhenii Reizner All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are
// met:
//
//   * Redistributions of source code must retain the above copyright
//     notice, this list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright
//     notice, this list of conditions and the following disclaimer in
//     the documentation and/or other materials provided with the
//     distribution.
//
//   * Neither the name of the copyright holder nor the names of its
//     contributors may be used to endorse or promote products derived
//     from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
// "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
// LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
// A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
// OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
// SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
// LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
// DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
// THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
