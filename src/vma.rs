//! Native still-picture compiler. Coordinates throughout are signed half-cells.
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    io::Write,
};
use vimmer_script::{AXES, Diagnostic, MAGIC, Point, Stroke, decode_vma, trace};

pub(crate) const MAX_BINARY: usize = 16 << 20;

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

pub(crate) fn compile(source: &str) -> Result<Vec<u8>, Diagnostic> {
    compile_with_budget(source, vimmer_script::DEFAULT_COMPILE_MOVES)
}

pub(crate) fn compile_with_budget(source: &str, budget: usize) -> Result<Vec<u8>, Diagnostic> {
    let mut picture = Picture::default();
    trace(source, budget, |step| {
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
    Ok(encode(&strokes))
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
fn decode(bytes: &[u8]) -> Result<Vec<Stroke>, &'static str> {
    decode_vma(bytes, usize::MAX)
}
#[path = "vma_decompile.rs"]
mod decompiler;

pub(crate) fn decompile(bytes: &[u8]) -> Result<String, &'static str> {
    decompiler::script(bytes)
}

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
    fn all_guide_scripts_are_complete_and_draw_ink() {
        let page = include_str!("../web/guides/index.html");
        let guides: Vec<_> = page
            .match_indices(r#"<code class="guide-script">"#)
            .collect();
        assert_eq!(guides.len(), 10);
        for (index, (offset, opening)) in guides.into_iter().enumerate() {
            let (source, _) = page[offset + opening.len()..]
                .split_once("</code>")
                .unwrap();
            let mut ink = Vec::new();
            trace(source, 8192, |step| ink.push(step.ink))
                .unwrap_or_else(|error| panic!("{source}: {error}"));
            assert!(ink.iter().any(|&flags| flags & 1 != 0), "{source}");
            if [4, 7, 9].contains(&index) {
                assert!(ink.iter().any(|&flags| flags & 1 == 0), "{source}");
            }
        }
    }

    #[test]
    fn empty_canvas_trace_agrees_with_live_playback() {
        use crate::{
            command,
            motion::{Motion, MotionMode},
            world::Position,
        };
        use bevy::prelude::Vec2;
        use vimmer_script::Step;

        fn point(p: Position) -> Point {
            std::array::from_fn(|i| p.cell[i] * 2 + i64::from(p.half[i]))
        }
        for source in [
            "l'lf(kl)f(hj)",
            "'glkg",
            "'ag'llg",
            "'glll'glllgg",
            "gl'gllglg",
            "ag sg a(kl) a(jl) g 'g sfk dddh g g",
            "galkahj'gdlgalkahjg",
            "gfg''gg",
            "g ag 'ag l g g g",
            include_str!("../assets/vimmy.vms"),
        ] {
            let mut expected = Vec::new();
            let mut motion = Motion::default();
            for command in command::parse(source).unwrap() {
                let input = command.input(&mut motion);
                motion.handle_input(input, 0., true, MotionMode::Full, Vec2::ONE);
                loop {
                    if let Some(step) = motion.step.take() {
                        expected.push(Step {
                            from: point(step.from),
                            to: point(step.endpoint()),
                            ink: u8::from(step.ink.draw)
                                | (u8::from(step.ink.mark_start) << 1)
                                | (u8::from(step.ink.mark_end) << 2),
                        });
                        motion.settle_step(step);
                    }
                    if !motion.replaying() {
                        break;
                    }
                    motion.tick_mode(0., &[], [false; 4], true, MotionMode::Full, Vec2::ONE);
                }
            }
            let mut actual = Vec::new();
            trace(source, usize::MAX, |step| actual.push(step)).unwrap();
            assert_eq!(actual, expected, "{source}");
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
        for source in ["glkhjg", "gjhklg", "k ljh", "gkljhkljhg"] {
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
        let split = format!("{}hah'k", "d".repeat(199) + "s"); // 999 + 2 cells
        assert_eq!(bytes, compile(&split).unwrap());
        let records = decode(&bytes).unwrap();
        assert_eq!(
            records,
            vec![
                Stroke {
                    start: [0, 0],
                    axis: 0,
                    len: 2002
                },
                Stroke {
                    start: [0, 2],
                    axis: 0,
                    len: 0
                },
            ]
        );
        assert_eq!(encode(&records), bytes);
    }

    // Start a closed walk at another vertex. This changes both the pen order and
    // the drawing's absolute canvas coordinates, but none of its final ink.
    fn assert_all_starts(moves: &[&str]) {
        let expected = compile(&moves.concat()).unwrap();
        for start in 1..moves.len() {
            let source = [moves[start..].concat(), moves[..start].concat()].concat();
            assert_eq!(compile(&source).unwrap(), expected, "{source}");
        }
        assert_eq!(compile(&decompile(&expected).unwrap()).unwrap(), expected);
    }

    #[test]
    fn closed_walks_from_different_vertices_preserve_the_exact_bytes() {
        assert_all_starts(&["l", "k", "h", "j"]);
        // Both diagonal slopes, half steps, cycles, retracing, and disconnected
        // ink: the reversed travel cycle marks its endpoints but not its corner.
        assert_all_starts(&[
            "f(kl)", "aglkg", "'gsljg", "(jl)", "fh", "fl", "(kh)", "'gkshg", "aghjg", "f(hj)",
        ]);
        assert_all_starts(&["'galkg", "'gfhjg", "'gfhhg"]);
    }

    #[test]
    fn anchor_uses_all_ink_not_the_first_stroke_or_pen_endpoint() {
        let diagonal = compile("(jl)").unwrap();
        assert_eq!(dump_text(&diagonal).unwrap(), b"0 2 2 0\n");
        assert_eq!(compile(&decompile(&diagonal).unwrap()).unwrap(), diagonal);
        assert_eq!(compile("").unwrap(), MAGIC);
        assert_eq!(compile("'glhg").unwrap(), b"VMA\x01\0\0\0");
        assert_eq!(compile("'l").unwrap(), compile("'h").unwrap());
        for (a, b) in [("(jl)", "(kl)"), ("l", "k"), ("'l", "'al"), ("'l", "l")] {
            assert_ne!(compile(a).unwrap(), compile(b).unwrap(), "{a} vs {b}");
        }
        assert_ne!(compile("lkhj").unwrap(), compile("llkkhhjj").unwrap());
    }

    #[test]
    fn anchored_extent_must_fit_even_if_original_endpoints_fit() {
        for axis in 0..2 {
            for extra in [0, 1] {
                let mut picture = Picture::default();
                let mut lo = [0; 2];
                let mut hi = [0; 2];
                lo[axis] = i64::from(i32::MIN);
                hi[axis] = -1 + extra;
                picture.line(lo, hi);
                if extra == 0 {
                    let strokes = picture.finish().unwrap();
                    assert_eq!(strokes[0].len, i64::from(i32::MAX));
                    assert_eq!(decode(&encode(&strokes)).unwrap(), strokes);
                } else {
                    assert_eq!(
                        picture.finish(),
                        Err("anchored drawing exceeds VMA coordinate range")
                    );
                }
            }
        }
    }

    #[test]
    fn large_staircases_from_opposite_ends_match_byte_for_byte() {
        let steps = 131_072;
        let bytes = compile(&"kl".repeat(steps)).unwrap();
        // Start at the far end, reverse traversal, and split every move.
        let other = "fhfhfjfj".repeat(steps);
        assert_eq!(other.len(), vimmer_script::MAX_TEXT_BYTES);
        assert_eq!(bytes, compile(&other).unwrap());
        assert_eq!(decode(&bytes).unwrap().len(), steps * 2);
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
