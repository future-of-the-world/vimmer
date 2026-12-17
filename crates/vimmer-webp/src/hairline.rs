//! Worker fast path for subpixel strokes. Keep the fixed-point coverage and
//! premultiplied source-over rounding of tiny-skia 0.12: the importer compares
//! every decoded pixel with the SVG render. No general-purpose shader dispatch
//! is needed for one constant ink color.
use crate::drawing_image::SIZE;
use crate::ink_svg::BODY_RGB;
use resvg::tiny_skia::PathSegment::{LineTo, MoveTo};
use resvg::tiny_skia::{ColorU8, FillRule, Paint, PixmapMut, Point, Transform};
use resvg::usvg::{Node, Tree};

pub fn render(tree: &Tree, transform: Transform, pixmap: &mut PixmapMut<'_>) {
    if hairlines(tree, transform, pixmap).is_none() {
        pixmap.data_mut().fill(0);
        resvg::render(tree, transform, pixmap);
    }
}

// Only called on ink_svg::draw output: filled circles, then one path of
// independent round-capped lines. Keep the SVG parser's exact transforms.
fn hairlines(tree: &Tree, mut transform: Transform, pixmap: &mut PixmapMut<'_>) -> Option<()> {
    let mut nodes = tree.root().children();
    while let [Node::Group(group)] = nodes {
        transform = transform.pre_concat(group.transform());
        nodes = group.children();
    }
    let (Node::Path(path), dots) = nodes.split_last()? else {
        return None;
    };
    let width = path.stroke()?.width().get() * transform.sx;
    if width >= 1. {
        return None;
    }
    let [r, g, b] = BODY_RGB;
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, 255);
    for node in dots {
        let Node::Path(dot) = node else { return None };
        pixmap.fill_path(dot.data(), &paint, FillRule::Winding, transform, None);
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
    use crate::drawing_image::{webp, webp_with};
    use vimmer_script::{Stroke, encode_strokes};

    #[test]
    fn matches_svg_with_crossings_dots_clipping_and_fractional_caps() {
        // Require the fast path, not just a successful fallback.
        let fast = |tree: &Tree, transform: Transform, pixmap: &mut PixmapMut<'_>| {
            hairlines(tree, transform, pixmap).unwrap();
        };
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
                webp_with(&bytes, fast).unwrap() == webp(&bytes).unwrap(),
                "span {span}"
            );
        }
    }

    #[test]
    fn keeps_wide_strokes_and_dots_on_the_reference_renderer() {
        for delta in [[0, 0], [10, 10]] {
            let bytes = encode_strokes(&[Stroke {
                start: [0, 0],
                delta,
            }]);
            assert!(webp_with(&bytes, render).unwrap() == webp(&bytes).unwrap());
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
