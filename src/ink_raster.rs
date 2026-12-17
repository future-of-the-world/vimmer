//! VMA fast paths for dense dots and subpixel strokes. Keep the fixed-point coverage and
//! premultiplied source-over rounding of tiny-skia 0.12: the importer compares
//! every decoded pixel with the SVG render. No general-purpose shader dispatch
//! is needed for one constant ink color.
use super::SIZE;
use crate::ink_svg::BODY_RGB;
use image::RgbaImage;
use resvg::tiny_skia::PathSegment::{LineTo, MoveTo};
use resvg::tiny_skia::{ColorU8, FillRule, Paint, Pixmap, PixmapMut, Point, Transform};
use resvg::usvg::{Node, Tree};

pub(super) fn render(tree: &Tree, transform: Transform, mut pixmap: Pixmap) -> RgbaImage {
    if render_ink(tree, transform, &mut pixmap.as_mut()).is_none() {
        pixmap.data_mut().fill(0);
        resvg::render(tree, transform, &mut pixmap.as_mut());
    }
    rgba(pixmap)
}

fn rgba(pixmap: Pixmap) -> RgbaImage {
    // Reuse the raster buffer. Transparent and opaque pixels already have
    // straight RGBA values; match tiny-skia's f64 demultiply for edge pixels.
    let mut pixels = pixmap.take();
    for p in pixels.as_chunks_mut::<4>().0 {
        if matches!(p[3], 1..=254) {
            let alpha = f64::from(p[3]) / 255.;
            for channel in &mut p[..3] {
                *channel = (f64::from(*channel) / alpha + 0.5) as u8;
            }
        }
    }
    RgbaImage::from_raw(SIZE, SIZE, pixels).unwrap()
}

// Use tiny-skia's same 4x4 sample grid, but skip its general RGBA shader
// pipeline per span. Resolve and blend one circle at a time: overlapping
// dots must retain the original draw order and per-layer rounding.
fn dense_dots(
    dots: &[Node],
    transform: Transform,
    paint: &Paint<'_>,
    pixmap: &mut PixmapMut<'_>,
) -> Option<()> {
    let mut mask = resvg::tiny_skia::Mask::new(SIZE * 4, SIZE * 4)?;
    let [r, g, b] = BODY_RGB;
    let stride = SIZE as usize;
    for node in dots {
        let Node::Path(dot) = node else { return None };
        let path = dot.data().clone().transform(transform)?;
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
                let pixel = &mut pixmap.data_mut()[start..start + 4];
                for (dst, src) in pixel.iter_mut().zip([r, g, b, 255]) {
                    let value = u32::from(*dst) * (255 - coverage) + u32::from(src) * coverage;
                    *dst = ((value + 255) >> 8) as u8;
                }
            }
        }
    }
    Some(())
}

// Only called on ink_svg::draw output: filled circles, then an optional
// path of round-capped lines. Keep the SVG parser's exact transforms.
fn render_ink(tree: &Tree, mut transform: Transform, pixmap: &mut PixmapMut<'_>) -> Option<()> {
    let mut nodes = tree.root().children();
    while let [Node::Group(group)] = nodes {
        transform = transform.pre_concat(group.transform());
        nodes = group.children();
    }
    let (dots, lines) = match nodes.split_last()? {
        (Node::Path(path), dots) if path.stroke().is_some() => (dots, Some(path)),
        _ => (nodes, None),
    };
    let [r, g, b] = BODY_RGB;
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, 255);
    // Only pay for a 4 MiB scratch mask when many small dots can share it.
    let diameter = 2. * crate::ink_svg::INK_RADIUS / crate::ink_svg::CELL * transform.sx;
    if dots.len() >= 128 && (1.0..=32.0).contains(&diameter) {
        dense_dots(dots, transform, &paint, pixmap)?;
    } else {
        if diameter >= 1. || lines.is_none() {
            return None;
        }
        for node in dots {
            let Node::Path(dot) = node else { return None };
            pixmap.fill_path(dot.data(), &paint, FillRule::Winding, transform, None);
        }
    }
    let Some(path) = lines else { return Some(()) };
    let stroke = path.stroke()?;
    let width = stroke.width().get() * transform.sx;
    if width >= 1. {
        pixmap.stroke_path(path.data(), &paint, &stroke.to_tiny_skia(), transform, None);
        return Some(());
    }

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
    let mut segments = path.data().segments();
    while let Some(segment) = segments.next() {
        let (MoveTo(mut a), Some(LineTo(mut b))) = (segment, segments.next()) else {
            return None;
        };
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
        extend(&mut a, b)?;
        extend(&mut b, a)?;
        let fixed = |p: Point| [(p.x * 64.) as i32, (p.y * 64.) as i32];
        canvas.line(fixed(a), fixed(b));
    }
    Some(())
}

fn mul(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 255) >> 8) as u8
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
    use crate::drawing_image::{render_svg, webp, webp_with};
    use vimmer_script::{Stroke, encode_strokes};

    // Require the fast path, not just a successful fallback.
    fn fast(tree: &Tree, transform: Transform, mut pixmap: Pixmap) -> RgbaImage {
        render_ink(tree, transform, &mut pixmap.as_mut()).unwrap();
        rgba(pixmap)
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
            let bytes = encode_strokes(&strokes);
            assert!(
                webp_with(&bytes, fast).unwrap() == webp_with(&bytes, render_svg).unwrap(),
                "span {span}"
            );
        }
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
            let bytes = encode_strokes(&strokes);
            assert!(webp_with(&bytes, fast).unwrap() == webp_with(&bytes, render_svg).unwrap());
        }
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
        let bytes = encode_strokes(&strokes);
        assert!(webp(&bytes).unwrap() == webp_with(&bytes, render_svg).unwrap());
    }

    #[test]
    fn webp_matches_svg_for_reversed_and_negative_desktop_strokes() {
        let bytes = encode_strokes(&[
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
        assert!(webp(&bytes).unwrap() == webp_with(&bytes, render_svg).unwrap());
    }

    #[test]
    fn keeps_wide_strokes_and_dots_on_the_reference_renderer() {
        for delta in [[0, 0], [10, 10]] {
            let bytes = encode_strokes(&[Stroke {
                start: [0, 0],
                delta,
            }]);
            assert!(webp(&bytes).unwrap() == webp_with(&bytes, render_svg).unwrap());
        }
    }
}

// Coverage math adapted from tiny-skia's scan/hairline_aa.rs.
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
