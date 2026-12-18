//! Compute round-capped stroke coverage as a union and blend dots in order.
//! Edge rounding follows tiny-skia 0.12 (notice in ink_raster).
use super::{RADIUS, SIDE, SIZE, composite};
use resvg::tiny_skia::{
    Paint, Path, PathBuilder,
    PathSegment::{LineTo, MoveTo},
    Pixmap, Point, Stroke, Transform,
};

const SAMPLES: usize = 4 * SIDE;
type Interval = (i32, i32);

// tiny-skia's 4x4 scan converter rounds y in 26.6 and walks x in 16.16.
// Keep the full x precision until after merging overlapping intervals.
#[inline(always)]
fn edge(a: [i32; 2], b: [i32; 2], out: &mut [i32]) -> Option<()> {
    let top = (a[1] + 32) >> 6;
    let stop = (b[1] + 32) >> 6;
    if top >= stop {
        return Some(());
    }
    let slope = ((b[0] - a[0]) << 16) / (b[1] - a[1]);
    let mut x = (a[0] + ((slope * (top * 64 + 32 - a[1])) >> 16)) << 10;
    for slot in out.get_mut(top as usize..stop as usize)? {
        *slot = x;
        x += slope;
    }
    Some(())
}

// A quarter cap consists of two monotone quads. At widths up to 8 px
// each quad has a single midpoint subdivision.
#[inline(always)]
fn quad(p: Point, q: Point, r: Point, out: &mut [i32]) -> Option<()> {
    let xy = |p: Point| [(p.x * 256.) as i32, (p.y * 256.) as i32];
    let (a, t, b) = (xy(p), xy(q), xy(r));
    let (a, b) = if a[1] <= b[1] { (a, b) } else { (b, a) };
    let m = std::array::from_fn(|i| (a[i] + 2 * t[i] + b[i]) >> 2);
    edge(a, m, out)?;
    edge(m, b, out)
}

// Split a rational quarter circle into the same two quadratic curves as
// tiny-skia-path. Work in local coordinates until after subdivision: even
// one rounding difference can move a sample to the other side of a cap.
#[inline(always)]
fn controls(a: Point, control: Point, b: Point) -> [Point; 3] {
    const W: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const S: f32 = 1. / (1. + W);
    let controls = |a: f32, c: f32, b: f32| {
        let w = c * W;
        [(a + w) * S, (a + 2. * w + b) * S * 0.5, (w + b) * S]
    };
    let x = controls(a.x, control.x, b.x);
    let mut y = controls(a.y, control.y, b.y);
    let between = |a: f32, c: f32, b: f32| (a - c) * (b - c) <= 0.;
    if between(a.y, control.y, b.y) {
        y[1] = y[1].clamp(a.y.min(b.y), a.y.max(b.y));
        if !between(a.y, y[0], y[1]) {
            y[0] = a.y;
        }
        if !between(y[1], y[2], b.y) {
            y[2] = b.y;
        }
    }
    std::array::from_fn(|i| Point::from_xy(x[i], y[i]))
}

#[inline(always)]
fn quarter(a: Point, control: Point, b: Point, ts: Transform, out: &mut [i32]) -> Option<()> {
    let [u, m, v] = controls(a, control, b);
    let map = |p: Point| Point::from_xy(p.x * ts.sx + ts.tx, p.y * ts.sy + ts.ty);
    quad(map(a), map(u), map(m), out)?;
    quad(map(m), map(v), map(b), out)
}

// Each segment is independent: two sides and two round caps, no joins.
// Keep the original winding and point order for coincident edges.
fn outline(path: &Path, scale: f32) -> Option<Path> {
    let count = path.len() / 2;
    let mut out = PathBuilder::with_capacity(count * 12, count * 19);
    let mut it = path.segments();
    while let Some(segment) = it.next() {
        let MoveTo(a) = segment else { return None };
        let LineTo(b) = it.next()? else { return None };
        let mut unit = Point::from_xy((b.x - a.x) * scale, (b.y - a.y) * scale);
        if !unit.normalize() {
            return None;
        }
        let n = Point::from_xy(unit.y * RADIUS, -unit.x * RADIUS);
        let start = a + n;
        out.move_to(start.x, start.y);
        for (center, normal) in [(b, n), (a, -n)] {
            let begin = center + normal;
            let end = center - normal;
            let tip = center + Point::from_xy(-normal.y, normal.x);
            out.line_to(begin.x, begin.y);
            for (p, c, q) in [(begin, tip + normal, tip), (tip, tip - normal, end)] {
                let [u, m, v] = controls(p, c, q);
                out.quad_to(u.x, u.y, m.x, m.y);
                out.quad_to(v.x, v.y, q.x, q.y);
            }
        }
        out.close();
    }
    out.finish()
}

fn intervals(
    path: &Path,
    ts: Transform,
    coverage: &mut [u16],
    ties: &mut [bool; SIDE],
) -> Option<()> {
    // Starts normally arrive in X order. Keep two open intervals per
    // subrow: a later cap at the same X can bridge the last gap. If a
    // noncanonical stroke reaches a flushed run, restart with tiny-skia.
    let mut rows = [(0, 0); SAMPLES];
    let mut prev = [(0, 0); SAMPLES];
    let mut done = [i32::MIN; SAMPLES];
    let flush = |y: usize, run: Interval, end: i32, dst: &mut [u16], ties: &mut [bool; SIDE]| {
        if y % 4 == 3 && run.1 == end && !sample(end).is_multiple_of(4) {
            ties[y / 4] = true;
        }
        accumulate(&mut dst[y / 4 * SIDE..][..SIDE], run, y % 4 == 3);
    };
    let mut left = [0; SAMPLES];
    let mut right = [0; SAMPLES];
    let mut it = path.segments();
    while let Some(segment) = it.next() {
        let MoveTo(a) = segment else { return None };
        let LineTo(b) = it.next()? else { return None };
        if a.x >= b.x {
            return None;
        }
        let length = (b.x - a.x) * ts.sx;
        // Match the rounded normal, not just its mathematical length.
        let radius = length * length.recip() * RADIUS;
        let top = a.y - radius;
        let bottom = a.y + radius;
        let y0 = top * ts.sy + ts.ty;
        let y1 = bottom * ts.sy + ts.ty;
        if (a.x - radius) * ts.sx + ts.tx < 0.
            || (b.x + radius) * ts.sx + ts.tx > SIZE as f32
            || y0 < 0.
            || y1 > SIZE as f32
        {
            return None;
        }
        let pt = Point::from_xy;
        let r = b.x + radius;
        let l = a.x - radius;
        quarter(pt(b.x, top), pt(r, top), pt(r, b.y), ts, &mut right)?;
        quarter(pt(r, b.y), pt(r, bottom), pt(b.x, bottom), ts, &mut right)?;
        quarter(pt(a.x, bottom), pt(l, bottom), pt(l, a.y), ts, &mut left)?;
        quarter(pt(l, a.y), pt(l, top), pt(a.x, top), ts, &mut left)?;
        let scan_y = |y: f32| ((y * 256.) as usize + 32) >> 6;
        for y in scan_y(y0)..scan_y(y1) {
            let (l, r) = (left[y], right[y]);
            let row = &mut rows[y];
            if l < done[y] {
                return None;
            }
            let prior = &mut prev[y];
            if row.1 == 0 {
                *row = (l, r);
            } else if l < row.1 {
                if r <= row.0 {
                    return None;
                }
                row.0 = row.0.min(l);
                row.1 = row.1.max(r);
                if prior.1 > row.0 && prior.1 != 0 {
                    row.0 = row.0.min(prior.0);
                    row.1 = row.1.max(prior.1);
                    *prior = (0, 0);
                }
            } else {
                if prior.1 != 0 {
                    flush(y, *prior, row.0, coverage, ties);
                    done[y] = prior.1;
                }
                *prior = *row;
                *row = (l, r);
            }
        }
    }
    for (y, run) in rows.into_iter().enumerate() {
        flush(y, prev[y], run.0, coverage, ties);
        accumulate(&mut coverage[y / 4 * SIDE..][..SIDE], run, y % 4 == 3);
    }
    Some(())
}

fn sample(x: i32) -> usize {
    ((x + 32768) >> 16).clamp(0, SAMPLES as i32) as usize
}

fn accumulate(coverage: &mut [u16], (left, right): Interval, last: bool) {
    let (start, end) = (sample(left), sample(right));
    if start >= end {
        return;
    }
    let first = start / 4;
    let stop = end / 4;
    if first == stop {
        coverage[first] += 16 * (end - start) as u16;
        return;
    }
    if start % 4 != 0 {
        coverage[first] += 16 * (4 - start % 4) as u16;
    }
    let full = 64 - u16::from(last);
    for v in &mut coverage[start.div_ceil(4)..stop] {
        *v += full;
    }
    if end % 4 != 0 {
        coverage[stop] += 16 * (end % 4) as u16;
    }
}

// Match the cubic flatness estimate of tiny-skia's scan converter.
// At <=12px diameter each quarter has at most eight segments, so the
// integer Bernstein polynomial is exact at its 16.16 subdivision points.
fn cubic(a: [i32; 2], b: [i32; 2], c: [i32; 2], d: [i32; 2], out: &mut [i32]) -> Option<()> {
    if (a[1] + 32) >> 6 == (d[1] + 32) >> 6 {
        return Some(());
    }
    let delta = |i: usize| {
        let p = ((a[i] * 8 - b[i] * 15 + c[i] * 6 + d[i]) * 19) >> 9;
        let q = ((a[i] + b[i] * 6 - c[i] * 15 + d[i] * 8) * 19) >> 9;
        p.abs().max(q.abs())
    };
    let (x, y) = (delta(0), delta(1));
    let dist = (x.max(y) + x.min(y) / 2 + 16) >> 5;
    let shift = 1 + ((32 - dist.leading_zeros()) >> 1);
    if shift > 3 {
        return None;
    }
    let n = 1 << shift;
    let mut prev = a;
    for i in 1..n {
        let j = n - i;
        let pt = std::array::from_fn(|k| {
            (j * j * j * a[k] + 3 * j * j * i * b[k] + 3 * i * i * j * c[k] + i * i * i * d[k])
                >> (3 * shift)
        });
        edge(prev, pt, out)?;
        prev = pt;
    }
    edge(prev, d, out)
}

pub(super) fn dots(
    points: impl Iterator<Item = Point>,
    ts: Transform,
    paint: &Paint<'_>,
    pixmap: &mut Pixmap,
) -> Option<()> {
    let ink = super::coverage_colors();
    let mut left = [0; SAMPLES];
    let mut right = [0; SAMPLES];
    let mut coverage = [0u16; SIDE];
    let arm = super::circle_arm();
    for dot in points {
        let bounds =
            |v: f32, shift: f32| ((v - RADIUS) * ts.sx + shift, (v + RADIUS) * ts.sx + shift);
        let (x0, x1) = bounds(dot.x, ts.tx);
        let (y0, y1) = bounds(dot.y, ts.ty);
        let sample = |v: f32| ((v * 256.) as usize + 32) >> 6;
        let (top, stop) = (sample(y0), sample(y1));
        // Across a power of two, the change in f32 precision can
        // introduce an extra Y extremum in tiny-skia's cubic splitter.
        // Leave those dots and clipped edges to its reference path.
        if x0 < 0.25
            || y0 < 0.25
            || x1 > SIZE as f32 - 0.25
            || y1 > SIZE as f32 - 0.25
            || (top != stop && y0.to_bits() >> 23 != y1.to_bits() >> 23)
        {
            pixmap.fill_path(
                &super::circle(dot)?,
                paint,
                resvg::tiny_skia::FillRule::Winding,
                ts,
                None,
            );
            continue;
        }
        if top == stop {
            continue;
        }
        let axis = |p: f32, lo: f32, hi: f32, offset: f32| {
            let coord = |a: f32| ((a * ts.sx + offset) * 256.) as i32;
            [
                (lo * 256.) as i32,
                coord((f64::from(p) - arm) as f32),
                coord(p),
                coord((f64::from(p) + arm) as f32),
                (hi * 256.) as i32,
            ]
        };
        let x = axis(dot.x, x0, x1, ts.tx);
        let y = axis(dot.y, y0, y1, ts.ty);
        for (u, v, out) in [(0, 1, &mut left), (4, 3, &mut right)] {
            cubic([x[2], y[0]], [x[v], y[0]], [x[u], y[1]], [x[u], y[2]], out)?;
            cubic([x[u], y[2]], [x[u], y[3]], [x[v], y[4]], [x[2], y[4]], out)?;
        }
        for row in top / 4..stop.div_ceil(4) {
            for sy in top.max(row * 4)..stop.min(row * 4 + 4) {
                accumulate(&mut coverage, (left[sy], right[sy]), sy % 4 == 3);
            }
            let first = x0 as usize;
            for (offset, value) in coverage[first..=x1 as usize].iter_mut().enumerate() {
                let alpha = std::mem::take(value);
                if alpha != 0 {
                    let p = (row * SIDE + first + offset) * 4;
                    composite(
                        &mut pixmap.data_mut()[p..p + 4],
                        u32::from(alpha.min(255)),
                        &ink,
                    );
                }
            }
        }
    }
    Some(())
}

// A full final subrow contributes 63 instead of 64. Where two edges
// coincide inside a pixel, path ordering decides whether tiny-skia sees
// one full run or two partial ones. Resolve only the affected rows there.
fn resolve_ties(
    path: &Path,
    style: &Stroke,
    transform: Transform,
    paint: &Paint<'_>,
    rows: &[bool; SIDE],
) -> Option<Pixmap> {
    let mut nearby = PathBuilder::new();
    let mut it = path.segments();
    while let Some(segment) = it.next() {
        let MoveTo(a) = segment else { return None };
        let LineTo(b) = it.next()? else { return None };
        let row = |y: f32| ((y * transform.sy + transform.ty) as usize).min(SIDE - 1);
        if rows[row(a.y - RADIUS)..=row(a.y + RADIUS)].contains(&true) {
            nearby.move_to(a.x, a.y);
            nearby.line_to(b.x, b.y);
        }
    }
    let mut reference = Pixmap::new(SIZE, SIZE)?;
    reference.stroke_path(&nearby.finish()?, paint, style, transform, None);
    Some(reference)
}

pub(super) fn coverage(
    path: &Path,
    style: &Stroke,
    transform: Transform,
    paint: &Paint<'_>,
    horizontal: bool,
) -> Option<Vec<u8>> {
    if !horizontal {
        let outline = outline(path, transform.sx)?;
        let mut mask = resvg::tiny_skia::Mask::new(SIZE, SIZE)?;
        mask.fill_path(
            &outline,
            resvg::tiny_skia::FillRule::Winding,
            true,
            transform,
        );
        return Some(mask.take());
    }
    let mut coverage = vec![0u16; SIDE * SIDE];
    let mut ties = [false; SIDE];
    intervals(path, transform, &mut coverage, &mut ties)?;
    if ties.contains(&true) {
        let reference = resolve_ties(path, style, transform, paint, &ties)?;
        for (y, row) in coverage.as_chunks_mut::<SIDE>().0.iter_mut().enumerate() {
            if ties[y] {
                for (x, alpha) in row.iter_mut().enumerate() {
                    *alpha = u16::from(reference.data()[(y * SIDE + x) * 4 + 3]);
                }
            }
        }
    }
    Some(coverage.into_iter().map(|a| a.min(255) as u8).collect())
}
