#[cfg(not(target_arch = "wasm32"))]
use std::{error::Error, io::Write};
#[cfg(test)]
use vimmer_script::compile_vms as compile;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use vimmer_script::compile_with_budget;
#[cfg(test)]
use vimmer_script::{MAGIC, trace};
#[cfg(test)]
use vimmer_script::{Point, canonical_strokes, encode_strokes as encode};
#[cfg(not(target_arch = "wasm32"))]
use vimmer_script::{Stroke, decode_vma};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_BINARY: usize = 16 << 20;

#[cfg(not(target_arch = "wasm32"))]
fn decode(bytes: &[u8]) -> Result<Vec<Stroke>, &'static str> {
    decode_vma(bytes, usize::MAX)
}
pub(crate) use vimmer_script::decompile_vma as decompile;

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
    fn all_guide_scripts_are_complete_and_draw_ink() {
        let page = include_str!("../web/tour/index.html");
        let guides: Vec<_> = page
            .match_indices(r#"<code class="guide-script">"#)
            .collect();
        assert_eq!(guides.len(), 12);
        for (index, (offset, opening)) in guides.into_iter().enumerate() {
            let (source, _) = page[offset + opening.len()..]
                .split_once("</code>")
                .unwrap();
            let mut ink = Vec::new();
            trace(source, 8192, |step| ink.push(step.ink))
                .unwrap_or_else(|error| panic!("{source}: {error}"));
            assert!(ink.iter().any(|&flags| flags & 1 != 0), "{source}");
            if [4, 7, 11].contains(&index) {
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
            "(akl)'(fhak)a((kl)l)f(akl)",
            "ag(agklgl)(hh)g(hl)j",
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
            delta: [len, 0],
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
        // Half-cell side length 2. Record order is start, then stroke delta.
        assert_eq!(
            &bytes,
            b"VMA\x01\x00\x00\x00\x04\x00\x00\x04\x00\x00\x04\x04\x00\x04\x03\x00\x04"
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
            dots.iter()
                .map(|s| (s.start, s.is_dot()))
                .collect::<Vec<_>>(),
            vec![([0, 0], true), ([2, 2], true)]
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
                    delta: [2002, 0]
                },
                Stroke {
                    start: [0, 2],
                    delta: [0, 0]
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
        assert_eq!(compile("'glhg").unwrap(), b"VMA\x01\0\0\0\0");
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
                let mut lo = [0; 2];
                let mut hi = [0; 2];
                lo[axis] = i64::from(i32::MIN);
                hi[axis] = -1 + extra;
                let input = encode(&[Stroke {
                    start: lo,
                    delta: std::array::from_fn(|i| hi[i] - lo[i]),
                }]);
                if extra == 0 {
                    let strokes = canonical_strokes(&input, 1).unwrap();
                    assert_eq!(strokes[0].delta[axis], i64::from(i32::MAX));
                    assert_eq!(decode(&encode(&strokes)).unwrap(), strokes);
                } else {
                    assert_eq!(
                        canonical_strokes(&input, 1),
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
