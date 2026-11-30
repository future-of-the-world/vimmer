//! Still-picture normalization shared by native tools, browser compilation and mint validation.
use crate::{Diagnostic, MAGIC, Point, Stroke, decode_vma, trace};
use std::collections::{BTreeMap, BTreeSet};

// (axis, intercept) identifies a line. t is its increasing x (or y for verticals).
fn project([x, y]: Point, axis: usize) -> (i64, i64) {
    match axis {
        0 => (y, x),
        1 => (x, y),
        2 => (y - x, x),
        _ => (y + x, x),
    }
}
fn unproject(b: i64, t: i64, axis: usize) -> Point {
    match axis {
        0 => [t, b],
        1 => [b, t],
        2 => [t, b + t],
        _ => [t, b - t],
    }
}
#[derive(Default)]
struct Picture {
    lines: BTreeMap<(usize, i64), Vec<(i64, i64)>>,
    dots: BTreeSet<Point>,
}
impl Picture {
    fn axis(a: Point, b: Point) -> usize {
        if a[0] == b[0] {
            1
        } else if a[1] == b[1] {
            0
        } else if (a[0] < b[0]) == (a[1] < b[1]) {
            2
        } else {
            3
        }
    }
    fn line(&mut self, a: Point, b: Point) {
        let axis = Self::axis(a, b);
        let (key, t) = project(a, axis);
        let (_, u) = project(b, axis);
        self.lines
            .entry((axis, key))
            .or_default()
            .push((t.min(u), t.max(u)));
    }
    fn erase(&mut self, a: Point, b: Point) {
        let axis = Self::axis(a, b);
        let (key, t) = project(a, axis);
        let (_, u) = project(b, axis);
        let (lo, hi) = (t.min(u), t.max(u));
        if let Some(spans) = self.lines.get_mut(&(axis, key)) {
            let mut right = Vec::new();
            spans.retain_mut(|(start, end)| {
                if *end <= lo || *start >= hi {
                    return true;
                }
                if *end > hi {
                    right.push((hi, *end));
                }
                *end = lo;
                *start < *end
            });
            spans.extend(right);
        }
        let bounds = if axis == 1 {
            [unproject(key, lo, axis), unproject(key, hi, axis)]
        } else {
            [[lo, i64::MIN], [hi, i64::MAX]]
        };
        let removed: Vec<_> = self
            .dots
            .range(bounds[0]..=bounds[1])
            .copied()
            .filter(|&p| {
                let (b, t) = project(p, axis);
                b == key && (lo..=hi).contains(&t)
            })
            .collect();
        for dot in removed {
            self.dots.remove(&dot);
        }
    }
    fn finish(mut self) -> Result<Vec<Stroke>, &'static str> {
        let mut out = Vec::new();
        for (&(axis, b), spans) in &mut self.lines {
            spans.sort_unstable();
            let mut n = 0;
            for i in 0..spans.len() {
                let (lo, hi) = spans[i];
                if n > 0 && lo <= spans[n - 1].1 {
                    spans[n - 1].1 = spans[n - 1].1.max(hi);
                } else {
                    spans[n] = (lo, hi);
                    n += 1;
                }
            }
            spans.truncate(n);
            out.extend(spans.iter().map(|&(lo, hi)| Stroke {
                start: unproject(b, lo, axis),
                axis,
                len: hi - lo,
            }));
        }
        for p in self.dots {
            let covered = (0..4).any(|axis| {
                let (b, t) = project(p, axis);
                self.lines.get(&(axis, b)).is_some_and(|spans| {
                    spans
                        .get(spans.partition_point(|&(_, hi)| hi < t))
                        .is_some_and(|&(lo, _)| lo <= t)
                })
            });
            if !covered {
                out.push(Stroke {
                    start: p,
                    axis: 0,
                    len: 0,
                });
            }
        }
        if !out.is_empty() {
            let mut min = [i64::MAX; 2];
            let mut max = [i64::MIN; 2];
            for stroke in &out {
                for p in [stroke.start, stroke.end()] {
                    for i in 0..2 {
                        min[i] = min[i].min(p[i]);
                        max[i] = max[i].max(p[i]);
                    }
                }
            }
            if (0..2).any(|i| max[i] - min[i] > i64::from(i32::MAX)) {
                return Err("anchored drawing exceeds VMA coordinate range");
            }
            for stroke in &mut out {
                stroke.start = std::array::from_fn(|i| stroke.start[i] - min[i]);
            }
        }
        out.sort_unstable();
        Ok(out)
    }
}

pub fn compile_vms(source: &str) -> Result<Vec<u8>, Diagnostic> {
    compile_with_budget(source, crate::DEFAULT_COMPILE_MOVES)
}

pub fn compile_with_budget(source: &str, budget: usize) -> Result<Vec<u8>, Diagnostic> {
    let mut picture = Picture::default();
    trace(source, budget, |step| {
        if step.ink & 8 != 0 {
            if step.ink & 1 != 0 {
                picture.erase(step.from, step.to);
            }
            if step.ink & 2 != 0 {
                picture.dots.remove(&step.from);
            }
            if step.ink & 4 != 0 {
                picture.dots.remove(&step.to);
            }
            return;
        }
        if step.ink & 1 != 0 {
            picture.line(step.from, step.to);
        }
        if step.ink & 2 != 0 {
            picture.dots.insert(step.from);
        }
        if step.ink & 4 != 0 {
            picture.dots.insert(step.to);
        }
    })?;
    let strokes = picture
        .finish()
        .map_err(|message| Diagnostic::new(message, 0..0, None))?;
    Ok(encode_strokes(&strokes))
}

// Header, then records until EOF. Each contains two zigzag delta varints from
// the previous start and one unsigned varint: 0 = dot, else 1 + (len-1)*4 + axis.
fn put(mut n: u64, out: &mut Vec<u8>) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}
pub fn encode_strokes(strokes: &[Stroke]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let mut prev = [0; 2];
    for s in strokes {
        for (x, p) in s.start.into_iter().zip(prev) {
            let d = x - p;
            put(((d << 1) ^ (d >> 63)) as u64, &mut out);
        }
        put(
            if s.len == 0 {
                0
            } else {
                1 + (s.len as u64 - 1) * 4 + s.axis as u64
            },
            &mut out,
        );
        prev = s.start;
    }
    out
}

pub fn canonical_strokes(bytes: &[u8], limit: usize) -> Result<Vec<Stroke>, &'static str> {
    let mut picture = Picture::default();
    for stroke in decode_vma(bytes, limit)? {
        if stroke.len == 0 {
            picture.dots.insert(stroke.start);
        } else {
            picture.line(stroke.start, stroke.end());
        }
    }
    picture.finish()
}

// Bounds are policy supplied by the caller, not limits of the file format.
pub fn validate_mint_vma(
    bytes: &[u8],
    max_bytes: usize,
    max_strokes: usize,
) -> Result<(), &'static str> {
    if bytes.len() > max_bytes {
        return Err("mint VMA too large");
    }
    let strokes = canonical_strokes(bytes, max_strokes)?;
    if strokes.is_empty() {
        return Err("empty scratch");
    }
    if encode_strokes(&strokes) != bytes {
        return Err("noncanonical VMA");
    }
    Ok(())
}
