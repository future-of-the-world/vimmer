//! Still-picture normalization shared by native tools, browser compilation and mint validation.
use crate::{Diagnostic, Point, Stroke, decode_vma, encode_strokes, trace};
use std::collections::{BTreeMap, BTreeSet};

const AXES: [Point; 4] = [[0, 1], [1, -1], [1, 0], [1, 1]];
type Line = (Point, i128);
type Span = (Point, Point);

fn direction(a: Point, b: Point) -> Point {
    let [dx, dy] = std::array::from_fn(|i| b[i] - a[i]);
    let (mut n, mut m) = (dx, dy.abs());
    while m != 0 {
        (n, m) = (m, n % m);
    }
    [dx / n, dy / n]
}

fn line(p: Point, dir: Point) -> Line {
    let [x, y] = p.map(i128::from);
    let [u, v] = dir.map(i128::from);
    (dir, u * y - v * x)
}

#[derive(Default)]
struct Picture {
    lines: BTreeMap<Line, Vec<Span>>,
    dots: BTreeSet<Point>,
}

impl Picture {
    fn segment(&mut self, a: Point, b: Point) {
        if a == b {
            self.dots.insert(a);
        } else {
            let (a, b) = (a.min(b), a.max(b));
            self.lines
                .entry(line(a, direction(a, b)))
                .or_default()
                .push((a, b));
        }
    }

    fn finish(mut self, mut dot_work: Option<&mut usize>) -> Result<Vec<Stroke>, &'static str> {
        let mut out = Vec::new();
        let mut first_by_dir = BTreeMap::<Point, Point>::new();
        for (&(dir, _), spans) in &mut self.lines {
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
            out.extend(spans.iter().map(|&(start, end)| Stroke {
                start,
                delta: std::array::from_fn(|i| end[i] - start[i]),
            }));
            if !self.dots.is_empty() && !AXES.contains(&dir) {
                let first = spans[0].0;
                first_by_dir
                    .entry(dir)
                    .and_modify(|p| *p = (*p).min(first))
                    .or_insert(first);
            }
        }
        let mut firsts: Vec<_> = first_by_dir.into_iter().map(|(d, p)| (p, d)).collect();
        firsts.sort_unstable();
        let mut firsts = firsts.into_iter().peekable();
        let mut active = Vec::new();
        for p in self.dots {
            while firsts.peek().is_some_and(|&(start, _)| start <= p) {
                active.push(firsts.next().unwrap().1);
            }
            // The on-chain scan only checks off-axis directions already seen at this point.
            if let Some(left) = dot_work.as_deref_mut() {
                *left = left
                    .checked_sub(active.len())
                    .ok_or("mint VMA dot work exceeds limit")?;
            }
            let covered = AXES.iter().chain(&active).any(|&dir| {
                self.lines.get(&line(p, dir)).is_some_and(|spans| {
                    spans
                        .get(spans.partition_point(|&(_, hi)| hi < p))
                        .is_some_and(|&(lo, _)| lo <= p)
                })
            });
            if !covered {
                out.push(Stroke {
                    start: p,
                    delta: [0, 0],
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
        if step.ink & 1 != 0 {
            picture.segment(step.from, step.to);
        }
        if step.ink & 2 != 0 {
            picture.dots.insert(step.from);
        }
        if step.ink & 4 != 0 {
            picture.dots.insert(step.to);
        }
    })?;
    let strokes = picture
        .finish(None)
        .map_err(|message| Diagnostic::new(message, 0..0, None))?;
    Ok(encode_strokes(&strokes))
}

fn picture(strokes: &[Stroke]) -> Picture {
    let mut picture = Picture::default();
    for stroke in strokes {
        picture.segment(stroke.start, stroke.end());
    }
    picture
}

pub fn normalize_strokes(strokes: &[Stroke]) -> Result<Vec<Stroke>, &'static str> {
    for s in strokes {
        for (x, d) in s.start.into_iter().zip(s.delta) {
            if i32::try_from(x).is_err() || i32::try_from(x.saturating_add(d)).is_err() {
                return Err("coordinate outside VMA range");
            }
        }
    }
    picture(strokes).finish(None)
}

pub fn canonical_strokes(bytes: &[u8], limit: usize) -> Result<Vec<Stroke>, &'static str> {
    picture(&decode_vma(bytes, limit)?).finish(None)
}

// Keep the existing geometry budget independent of physical compression.
// Charge one unit per seven significant bits (at least one) for each signed
// start offset and vector component, plus four per drawing.
fn dot_budget(strokes: &[Stroke]) -> usize {
    let mut previous = [0; 2];
    let mut units = 4;
    for s in strokes {
        for i in 0..2 {
            for n in [s.start[i] - previous[i], s.delta[i]] {
                let bits = ((n << 1) ^ (n >> 63)) as u64;
                units += ((64 - bits.leading_zeros()).max(1) as usize).div_ceil(7);
            }
        }
        previous = s.start;
    }
    units
}

pub fn validate_mint_vma(
    bytes: &[u8],
    max_bytes: usize,
    max_strokes: usize,
) -> Result<(), &'static str> {
    validated_drawing(bytes, max_bytes, max_strokes).map(|_| ())
}

pub(crate) fn validated_drawing(
    bytes: &[u8],
    max_bytes: usize,
    max_strokes: usize,
) -> Result<(Vec<Stroke>, usize), &'static str> {
    if bytes.len() > max_bytes {
        return Err("mint VMA too large");
    }
    let decoded = decode_vma(bytes, max_strokes)?;
    let budget = dot_budget(&decoded);
    let mut left = budget;
    let strokes = picture(&decoded).finish(Some(&mut left))?;
    if strokes.is_empty() {
        return Err("empty scratch");
    }
    if encode_strokes(&strokes) != bytes {
        return Err("noncanonical VMA");
    }
    Ok((strokes, budget - left))
}
