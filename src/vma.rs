//! Still-picture compiler and web previews. Coordinates throughout are signed half-cells.
use super::{Motion, MotionMode, Step};
use crate::{command, world::Position};
use bevy::prelude::Vec2;
#[cfg(not(target_arch = "wasm32"))]
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    io::Write,
};

type Point = [i64; 2];
const AXES: [Point; 4] = [[1, 0], [0, 1], [1, 1], [1, -1]];
const MAGIC: &[u8] = b"VMA\x01";
const MAX_TICKS: usize = 262_144;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_BINARY: usize = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Stroke {
    start: Point,
    axis: usize,
    len: i64,
}

impl Stroke {
    fn end(self) -> Point {
        std::array::from_fn(|i| self.start[i] + AXES[self.axis][i] * self.len)
    }
}

// (axis, intercept) identifies a line. t is its increasing x (or y for verticals).
#[cfg(not(target_arch = "wasm32"))]
fn project([x, y]: Point, axis: usize) -> (i64, i64) {
    match axis {
        0 => (y, x),
        1 => (x, y),
        2 => (y - x, x),
        _ => (y + x, x),
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn unproject(b: i64, t: i64, axis: usize) -> Point {
    match axis {
        0 => [t, b],
        1 => [b, t],
        2 => [t, b + t],
        _ => [t, b - t],
    }
}
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Picture {
    lines: BTreeMap<(usize, i64), Vec<(i64, i64)>>,
    dots: BTreeSet<Point>,
}
#[cfg(not(target_arch = "wasm32"))]
impl Picture {
    fn line(&mut self, a: Point, b: Point) {
        let axis = if a[0] == b[0] {
            1
        } else if a[1] == b[1] {
            0
        } else if (a[0] < b[0]) == (a[1] < b[1]) {
            2
        } else {
            3
        };
        let (key, t) = project(a, axis);
        let (_, u) = project(b, axis);
        self.lines
            .entry((axis, key))
            .or_default()
            .push((t.min(u), t.max(u)));
    }
    fn finish(mut self) -> Vec<Stroke> {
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
        out.sort_unstable();
        out
    }
}

fn point(p: Position) -> Point {
    std::array::from_fn(|i| p.cell[i] * 2 + i64::from(p.half[i]))
}
fn trace(
    source: &str,
    mut visit: impl FnMut(&Step) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let commands = command::parse(source).ok_or("invalid Vimmerscript")?;
    let mut motion = Motion::default(); // Empty terrain, origin, default distance/ink.
    let mut ticks = 0;
    for command in commands {
        let input = command.input(&mut motion);
        motion.handle_input(input, 0., true, MotionMode::Full, Vec2::ONE);
        loop {
            // Consume the precise admitted step *before* display interpolation or rasterization.
            if let Some(step) = motion.step.take() {
                visit(&step)?;
                motion.settle_step(step);
            }
            if !motion.replaying() {
                break;
            }
            ticks += 1;
            if ticks > MAX_TICKS {
                return Err("cycle expansion exceeds compiler limit");
            }
            motion.tick_mode(0., &[], [false; 4], true, MotionMode::Full, Vec2::ONE);
        }
    }
    if motion.recording() {
        return Err("unclosed recording");
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn compile(source: &str) -> Result<Vec<u8>, &'static str> {
    let mut picture = Picture::default();
    trace(source, |step| {
        let a = point(step.from);
        let b = point(step.endpoint());
        if step.ink.draw {
            picture.line(a, b);
        }
        if step.ink.mark_start {
            picture.dots.insert(a);
        }
        if step.ink.mark_end {
            picture.dots.insert(b);
        }
        Ok(())
    })?;
    Ok(encode(&picture.finish()))
}

// Header, then records until EOF. Each contains two zigzag delta varints from
// the previous start and one unsigned varint: 0 = dot, else 1 + (len-1)*4 + axis.
#[cfg(not(target_arch = "wasm32"))]
fn put(mut n: u64, out: &mut Vec<u8>) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}
#[cfg(not(target_arch = "wasm32"))]
fn encode(strokes: &[Stroke]) -> Vec<u8> {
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
fn get(bytes: &mut &[u8]) -> Result<u64, &'static str> {
    let mut n = 0;
    for shift in (0..=63).step_by(7) {
        let (&b, rest) = bytes.split_first().ok_or("truncated record")?;
        *bytes = rest;
        if shift == 63 && b > 1 {
            return Err("varint overflow");
        }
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return if shift > 0 && b == 0 {
                Err("nonminimal varint")
            } else {
                Ok(n)
            };
        }
    }
    Err("varint overflow")
}
fn decode(bytes: &[u8]) -> Result<Vec<Stroke>, &'static str> {
    let mut bytes = bytes.strip_prefix(MAGIC).ok_or("not VMA version 1")?;
    let mut prev = [0i64; 2];
    let mut out = Vec::new();
    while !bytes.is_empty() {
        for x in &mut prev {
            let u = get(&mut bytes)?;
            let d = (u >> 1) as i64 ^ -((u & 1) as i64);
            *x = x.checked_add(d).ok_or("coordinate overflow")?;
            i32::try_from(*x).map_err(|_| "coordinate outside VMA range")?;
        }
        let op = get(&mut bytes)?;
        let (axis, len) = if op == 0 {
            (0, 0)
        } else {
            (((op - 1) % 4) as usize, ((op - 1) / 4 + 1) as i64)
        };
        let s = Stroke {
            start: prev,
            axis,
            len,
        };
        if s.end().iter().any(|&x| i32::try_from(x).is_err()) {
            return Err("endpoint outside VMA range");
        }
        out.push(s);
    }
    Ok(out)
}

// A compact array for Canvas 2D: x0, y0, x1, y1, then line/start dot/end dot bits.
// A VMS keeps travel order and inkless moves. A VMA is strictly a still picture.
#[cfg(any(target_arch = "wasm32", test))]
const MAX_PREVIEW_STROKES: usize = 8192;

#[cfg(any(target_arch = "wasm32", test))]
fn push_preview(out: &mut Vec<f64>, [x, y]: Point, [u, v]: Point, flags: u8) {
    out.extend([x as f64, y as f64, u as f64, v as f64, f64::from(flags)]);
}

#[cfg(any(target_arch = "wasm32", test))]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub fn preview_vms(source: &str) -> Result<Vec<f64>, String> {
    if source.len() > 64 * 1024 {
        return Err("Vimmerscript too large for a preview".into());
    }
    let mut out = Vec::new();
    trace(source, |step| {
        if out.len() / 5 == MAX_PREVIEW_STROKES {
            return Err("too many moves for a preview");
        }
        let flags = u8::from(step.ink.draw)
            | (u8::from(step.ink.mark_start) << 1)
            | (u8::from(step.ink.mark_end) << 2);
        push_preview(&mut out, point(step.from), point(step.endpoint()), flags);
        Ok(())
    })?;
    Ok(out)
}

#[cfg(any(target_arch = "wasm32", test))]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub fn preview_vma(bytes: &[u8]) -> Result<Vec<f64>, String> {
    if bytes.len() > 256 * 1024 {
        return Err("VimmerAssembly too large for a preview".into());
    }
    let strokes = decode(bytes)?;
    if strokes.len() > MAX_PREVIEW_STROKES {
        return Err("too many strokes for a preview".into());
    }
    let mut out = Vec::with_capacity(strokes.len() * 5);
    for s in strokes {
        push_preview(&mut out, s.start, s.end(), if s.len == 0 { 2 } else { 1 });
    }
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "vma_decompile.rs"]
mod decompiler;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn decompile(bytes: &[u8]) -> Result<String, &'static str> {
    decompiler::script(bytes)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn dump_text(bytes: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut out = Vec::new();
    for s in decode(bytes)? {
        let [x, y] = s.start;
        let [u, v] = s.end();
        writeln!(out, "{x} {y} {u} {v}")?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_preserve_vms_order_and_gaps_but_vma_only_contains_visible_ink() {
        let source = "g l 'l l g";
        assert_eq!(
            preview_vms(source).unwrap(),
            [0., 0., 2., 0., 1., 2., 0., 4., 0., 6., 4., 0., 6., 0., 1.]
        );
        assert_eq!(
            preview_vma(&compile(source).unwrap()).unwrap(),
            [0., 0., 2., 0., 1., 4., 0., 6., 0., 1.]
        );
        assert!(preview_vms("g l ;l g").is_err());
        assert!(preview_vms("g l").is_err());
        assert!(preview_vma(b"not a VMA").is_err());
        assert!(
            !preview_vma(include_bytes!("../assets/vimmy.vma"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn all_landing_guide_scripts_are_complete_and_draw_ink() {
        let landing = include_str!("../web/index.html");
        let guides: Vec<_> = landing
            .match_indices(r#"<code class="guide-script">"#)
            .collect();
        assert_eq!(guides.len(), 10);
        for (index, (offset, opening)) in guides.into_iter().enumerate() {
            let (source, _) = landing[offset + opening.len()..]
                .split_once("</code>")
                .unwrap();
            let trace = preview_vms(source).unwrap_or_else(|error| panic!("{source}: {error}"));
            let (steps, remainder) = trace.as_chunks::<5>();
            assert!(remainder.is_empty());
            assert!(steps.iter().any(|step| step[4] as u8 & 1 != 0), "{source}");
            if [4, 7, 9].contains(&index) {
                assert!(steps.iter().any(|step| step[4] as u8 & 1 == 0), "{source}");
            }
        }
    }

    #[test]
    fn decompile_normalizes_unordered_overlapping_strokes_and_splits_long_moves() {
        let s = |x, len| Stroke {
            start: [x, 0],
            axis: 0,
            len,
        };
        let input = encode(&[s(1999, 2), s(2000, 0), s(0, 2000)]);
        let script = decompile(&input).unwrap();
        assert_eq!(compile(&script).unwrap(), encode(&[s(0, 2001)]));
    }

    #[test]
    fn square_has_one_encoding() {
        let bytes = compile("gkljhg").unwrap();
        for source in ["glkhjg", "k ljh", "gkljhkljhg"] {
            assert_eq!(compile(source).unwrap(), bytes);
        }
        // Half-cell side length 2. Record order is start, then axis.
        assert_eq!(
            &bytes,
            b"VMA\x01\x00\x00\x05\x00\x00\x06\x00\x04\x05\x04\x03\x06"
        );
        let strokes = decode(&bytes).unwrap();
        assert_eq!(encode(&strokes), bytes);
    }
    #[test]
    fn halves_dots_and_cycles() {
        for (a, b) in [
            ("flfl", "l"),
            ("ag(kl)g", "a(lk)"),
            ("gagllgg", "sl"),
            ("'glkg", "'gklg"),
            ("'l'hl", "l"),
            ("(hj)(lk)(hj)", "(jh)"),
        ] {
            assert_eq!(compile(a), compile(b), "{a} vs {b}");
        }
        let dots = decode(&compile("'glkg").unwrap()).unwrap();
        assert_eq!(
            dots.iter().map(|s| (s.start, s.len)).collect::<Vec<_>>(),
            vec![([0, 0], 0), ([2, 2], 0)]
        );
        assert_ne!(compile("'l"), compile("l"));
        assert!(compile("gkl").is_err());
        assert!(compile("lc").is_err());
    }
    #[test]
    fn large_lengths_and_negative_coordinates_round_trip() {
        let bytes = compile(&format!("{}h'k", "d".repeat(200))).unwrap();
        let records = decode(&bytes).unwrap();
        assert_eq!(
            records,
            vec![
                Stroke {
                    start: [-1998, 0],
                    axis: 0,
                    len: 1998
                },
                Stroke {
                    start: [-1998, 2],
                    axis: 0,
                    len: 0
                },
            ]
        );
        assert_eq!(encode(&records), bytes);
    }

    #[test]
    fn rejects_malformed_binary() {
        for b in [
            b"VMA\x02".as_slice(),
            b"VMA\x01\x00",
            b"VMA\x01\x80\x00\x00\x00",
            b"VMA\x01\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff",
        ] {
            assert!(decode(b).is_err());
        }
    }
}
