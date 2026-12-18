//! Scan round-capped horizontal strokes as a union, not one translucent
//! layer per span. Edge rounding follows tiny-skia 0.12 (notice in ink_raster).
use super::{RADIUS, SIDE, SIZE, composite};
use resvg::tiny_skia::{
    Paint, Path, PathBuilder,
    PathSegment::{Close, LineTo, MoveTo, QuadTo},
    Pixmap, Point, Stroke, Transform,
};

const SAMPLES: usize = 4 * SIDE;
type Interval = (i32, i32);

// tiny-skia's 4x4 scan converter rounds y in 26.6 and walks x in 16.16.
// Keep the full x precision until after merging overlapping intervals.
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
fn quad(p: Point, q: Point, r: Point, out: &mut [i32]) -> Option<()> {
    let xy = |p: Point| [(p.x * 256.) as i32, (p.y * 256.) as i32];
    let (a, t, b) = (xy(p), xy(q), xy(r));
    let (a, b) = if a[1] <= b[1] { (a, b) } else { (b, a) };
    let m = std::array::from_fn(|i| (a[i] + 2 * t[i] + b[i]) >> 2);
    edge(a, m, out)?;
    edge(m, b, out)
}

fn intervals(outline: &Path) -> Option<Vec<Vec<Interval>>> {
    let mut rows = vec![Vec::new(); SAMPLES];
    let mut left = [0; SAMPLES];
    let mut right = [0; SAMPLES];
    let mut it = outline.segments();
    while let Some(segment) = it.next() {
        let MoveTo(start) = segment else { return None };
        let mut cap = |out: &mut [i32]| {
            let LineTo(mut p) = it.next()? else {
                return None;
            };
            for _ in 0..4 {
                let QuadTo(q, r) = it.next()? else {
                    return None;
                };
                quad(p, q, r, out)?;
                p = r;
            }
            Some(p)
        };
        let end = cap(&mut right)?;
        cap(&mut left)?;
        if !matches!(it.next(), Some(Close)) {
            return None;
        }
        let sample = |y: f32| ((y * 256.) as usize + 32) >> 6;
        let (top, stop) = (sample(start.y), sample(end.y));
        if stop < top || stop > SAMPLES {
            return None;
        }
        for y in top..stop {
            rows[y].push((left[y], right[y]));
        }
    }
    Some(rows)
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

pub(super) fn fill(
    path: &Path,
    style: &Stroke,
    transform: Transform,
    paint: &Paint<'_>,
    pixmap: &mut Pixmap,
) -> Option<()> {
    let outline = path.stroke(style, transform.sx)?.transform(transform)?;
    // Even a single ulp outside the image switches tiny-skia to its edge
    // clipper, which can change the subdivision of other caps as well.
    let bounds = outline.bounds();
    if bounds.left() < 0.
        || bounds.top() < 0.
        || bounds.right() > SIZE as f32
        || bounds.bottom() > SIZE as f32
    {
        pixmap.fill_path(
            &outline,
            paint,
            resvg::tiny_skia::FillRule::Winding,
            Transform::identity(),
            None,
        );
        return Some(());
    }
    let mut rows = intervals(&outline)?;
    let mut coverage = vec![0u16; SIDE * SIDE];
    let mut ties = [false; SIDE];
    for (y, runs) in rows.iter_mut().enumerate() {
        if runs.is_empty() {
            continue;
        }
        runs.sort_unstable();
        let mut merged = runs[0];
        let last = y % 4 == 3;
        let dst = &mut coverage[y / 4 * SIDE..][..SIDE];
        for &(l, r) in &runs[1..] {
            if l < merged.1 {
                merged.1 = merged.1.max(r);
            } else {
                if last && l == merged.1 && !sample(l).is_multiple_of(4) {
                    ties[y / 4] = true;
                }
                accumulate(dst, merged, last);
                merged = (l, r);
            }
        }
        accumulate(dst, merged, last);
    }
    // Do not touch the destination until all fallible work has succeeded.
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
    let ink = super::coverage_colors();
    for (dst, alpha) in pixmap
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(coverage)
    {
        if alpha != 0 {
            composite(dst, u32::from(alpha.min(255)), &ink);
        }
    }
    Some(())
}
