//! Export the public ink inventory, independently of camera and map sampling.

use super::Paths;
use crate::{art, motion::CELL, world::Cell};
use bevy::math::Vec2;
use std::fmt::Write;

type Point = [f64; 2];

fn drawing_svg(ink: &Paths, origin: Cell, growing: Option<(Vec2, Vec2)>) -> Option<String> {
    let radius = f64::from(art::INK_RADIUS / CELL);
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    let mut lines = String::new();
    let mut dots = String::new();
    let segment = |a: Point, b: Point| {
        let [x, y] = [a[0], -a[1]];
        let [u, v] = [b[0], -b[1]];
        min[0] = min[0].min(x.min(u));
        min[1] = min[1].min(y.min(v));
        max[0] = max[0].max(x.max(u));
        max[1] = max[1].max(y.max(v));
        if a == b {
            write!(dots, "<circle cx=\"{x}\" cy=\"{y}\" r=\"{radius}\"/>").unwrap();
        } else {
            write!(lines, "M{x} {y}L{u} {v}").unwrap();
        }
    };
    visit_segments(ink, origin, growing, segment);
    if lines.is_empty() && dots.is_empty() {
        return None;
    }
    let [x, y] = min.map(|v| v - radius);
    let [width, height] = std::array::from_fn(|i| (max[i] - min[i]) + radius * 2.0);
    let color = art::BODY_INK.to_srgba().to_hex();
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{x} {y} {width} {height}\"><g fill=\"{color}\">{dots}<path fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\" stroke-linecap=\"round\" d=\"{lines}\"/></g></svg>",
        radius * 2.0,
    ))
}

fn visit_segments(
    ink: &Paths,
    origin: Cell,
    growing: Option<(Vec2, Vec2)>,
    mut segment: impl FnMut(Point, Point),
) {
    if !ink.hide_spawn {
        let spawn = origin.map(|n| n.wrapping_neg() as f64);
        segment(spawn, spawn);
    }
    for &(from, to) in &ink.vectors {
        let local = |p: crate::world::Position| {
            std::array::from_fn(|i| {
                p.cell[i].wrapping_sub(origin[i]) as f64 + f64::from(p.half[i]) * 0.5
            })
        };
        segment(local(from), local(to));
    }
    for (phase, path) in std::iter::once(([0, 0], ink)).chain(
        ink.shifted
            .iter()
            .map(|(&phase, path)| (phase, path.as_ref())),
    ) {
        let position = |cell: Cell| -> Point {
            std::array::from_fn(|i| {
                cell[i].wrapping_sub(origin[i]) as f64 + f64::from(phase[i]) * 0.5
            })
        };
        for &(a, b) in &path.edges {
            segment(position(a), position(b));
        }
        for (&(a, b), &[left, right]) in &path.tips {
            let start = position(a);
            let end = position(b);
            let at = |t: f64| std::array::from_fn(|i| start[i] + (end[i] - start[i]) * t);
            if left > 0.0 {
                segment(start, at(f64::from(left)));
            }
            if right > 0.0 {
                segment(at(1.0 - f64::from(right)), end);
            }
        }
        for (&cell, stamps) in &path.dots {
            let base = position(cell);
            for stamp in stamps {
                let point = std::array::from_fn(|i| base[i] + f64::from(f32::from_bits(stamp[i])));
                segment(point, point);
            }
        }
    }
    if let Some((a, b)) = growing {
        segment(a.to_array().map(f64::from), b.to_array().map(f64::from));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum DraftError {
    OffGrid,
    Note(&'static str),
}

fn drawing_vma(
    ink: &Paths,
    origin: Cell,
    growing: Option<(Vec2, Vec2)>,
) -> Result<Vec<u8>, DraftError> {
    use vimmer_script::{
        BROWSER_VMA_BYTES, BROWSER_VMA_STROKES, Stroke, canonical_strokes, encode_strokes,
    };

    const RANGE: DraftError =
        DraftError::Note("This drawing spans too far for VMS or Vimmers. Try SVG or PNG.");
    const SIZE: DraftError = DraftError::Note(
        "This drawing has too many strokes or bytes for VMS or Vimmers. Try SVG or PNG.",
    );
    let mut min = [i64::MAX; 2];
    let mut max = [i64::MIN; 2];
    let mut strokes = Vec::new();
    let mut error = None;
    visit_segments(ink, origin, growing, |a, b| {
        if error.is_some() {
            return;
        }
        let mut points = [[0_i64; 2]; 2];
        for (src, dst) in [a, b].into_iter().zip(&mut points) {
            for i in 0..2 {
                let half = src[i] * 2.0;
                // Stay within the exact integer range of the intermediate coordinates.
                if half.abs() >= (1_u64 << 53) as f64 {
                    error = Some(RANGE);
                    return;
                }
                if half.fract() != 0.0 {
                    error = Some(DraftError::OffGrid);
                    return;
                }
                dst[i] = half as i64;
                min[i] = min[i].min(dst[i]);
                max[i] = max[i].max(dst[i]);
            }
        }
        points.sort_unstable();
        let [start, end] = points;
        let delta: [i64; 2] = std::array::from_fn(|i| end[i] - start[i]);
        strokes.push(Stroke { start, delta });
    });
    if let Some(error) = error {
        return Err(error);
    }
    if strokes.is_empty() {
        return Err(DraftError::Note("There is no ink to export yet."));
    }
    if (0..2).any(|i| max[i] - min[i] > i64::from(i32::MAX)) {
        return Err(RANGE);
    }
    for stroke in &mut strokes {
        stroke.start = std::array::from_fn(|i| stroke.start[i] - min[i]);
    }
    // Merge adjacent edges and omit redundant dots before applying the gallery byte limit.
    let canonical =
        canonical_strokes(&encode_strokes(&strokes), usize::MAX).map_err(DraftError::Note)?;
    let bytes = encode_strokes(&canonical);
    if canonical.len() > BROWSER_VMA_STROKES || bytes.len() > BROWSER_VMA_BYTES {
        return Err(SIZE);
    }
    Ok(bytes)
}

#[cfg(target_arch = "wasm32")]
pub(crate) mod browser {
    use super::*;
    use crate::{
        game::{Game, Mode},
        motion::Motion,
    };
    use bevy::prelude::Res;
    use std::cell::RefCell;
    use wasm_bindgen::prelude::wasm_bindgen;

    #[derive(Default)]
    #[wasm_bindgen]
    pub struct CanvasExport {
        svg: String,
        vms: Option<String>,
        vma: Vec<u8>,
        draft_note: Option<String>,
    }

    #[wasm_bindgen]
    impl CanvasExport {
        pub fn take_svg(&mut self) -> String {
            std::mem::take(&mut self.svg)
        }

        pub fn take_vms(&mut self) -> Option<String> {
            self.vms.take()
        }

        pub fn take_vma(&mut self) -> Vec<u8> {
            std::mem::take(&mut self.vma)
        }

        pub fn take_draft_note(&mut self) -> Option<String> {
            self.draft_note.take()
        }
    }

    enum Export {
        Pending,
        Ready(CanvasExport),
    }

    thread_local! {
        static EXPORT: RefCell<Option<Export>> = const { RefCell::new(None) };
    }

    #[wasm_bindgen]
    pub fn set_canvas_export_requested(requested: bool) {
        EXPORT.replace(requested.then_some(Export::Pending));
        if requested {
            crate::web_pacing::wake();
        }
    }

    #[wasm_bindgen]
    pub fn take_canvas_export() -> Option<CanvasExport> {
        match EXPORT.with_borrow_mut(|state| state.take_if(|job| matches!(job, Export::Ready(_)))) {
            Some(Export::Ready(svg)) => Some(svg),
            _ => None,
        }
    }

    pub(crate) fn snapshot(game: Res<Game>, motion: Res<Motion>) {
        if EXPORT.with_borrow(|state| !matches!(state, Some(Export::Pending))) {
            return;
        }
        let mut drawing = CanvasExport::default();
        if game.mode == Mode::Canvas && !game.transitioning() {
            let growing = motion.trace_tip(motion.cell);
            if let Some(svg) = drawing_svg(&motion.ink, motion.cell, growing) {
                drawing.svg = svg;
                match drawing_vma(&motion.ink, motion.cell, growing) {
                    Ok(bytes) => {
                        match vimmer_script::decompile_vma(&bytes) {
                            Ok(vms) => drawing.vms = Some(vms),
                            Err(reason) => {
                                drawing.draft_note =
                                    Some(format!("Could not export VMS: {reason}."));
                            }
                        }
                        drawing.vma = bytes;
                    }
                    Err(DraftError::OffGrid) => {
                        let message = if growing.is_some() {
                            "Let Vimmy finish, then press E to export again."
                        } else {
                            "Some ink is off the half-cell grid and can’t be exported as VMS or sent to Vimmers. Try SVG or PNG."
                        };
                        drawing.draft_note = Some(message.into());
                    }
                    Err(DraftError::Note(message)) => drawing.draft_note = Some(message.into()),
                }
            }
        }
        EXPORT.replace(Some(Export::Ready(drawing)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::Position;

    #[test]
    fn vma_keeps_half_cells_and_compresses_long_lines_before_checking_size() {
        let start = [i64::MAX - 20_000, -900_000];
        let mut ink = Paths::without_spawn();
        ink.record(start, [10_000, 0]);
        ink.record_exact(Position::whole(start).advance([1, 1]), [0, 1], 1.0);
        let bytes = drawing_vma(&ink, start, None).unwrap();
        vimmer_script::validate_mint_vma(&bytes, 8192, 8192).unwrap();
        let strokes = vimmer_script::decode_vma(&bytes, 2).unwrap();
        assert_eq!(strokes[0].end(), [20_000, 0]);
        assert_eq!(strokes[1].start, [1, 1]);
        assert_eq!(strokes[1].end(), [1, 2]);

        ink.dot(start, Vec2::new(0.25, 0.0));
        assert_eq!(drawing_vma(&ink, start, None), Err(DraftError::OffGrid));
        assert!(drawing_svg(&ink, start, None).is_some());
    }

    #[test]
    fn vma_exports_completed_multicell_half_steps_without_rounding() {
        for phase in [[0, 0], [1, 0], [0, 1], [1, 1]] {
            let from = Position {
                cell: [0, 0],
                half: phase,
            };
            for delta in [[5, 0], [0, -5], [5, 5], [-5, 5], [67, 0]] {
                let mut ink = Paths::without_spawn();
                ink.record_exact(from, delta, 1.0);
                let bytes = drawing_vma(&ink, [0, 0], None).unwrap();
                let strokes = vimmer_script::decode_vma(&bytes, 1).unwrap();
                assert_eq!(
                    strokes[0].delta,
                    if delta < [0, 0] {
                        delta.map(|d| -d)
                    } else {
                        delta
                    },
                    "phase {phase:?}, step {delta:?}"
                );
            }
        }
    }

    #[test]
    fn exports_a_half_grid_stroke_at_an_arbitrary_slope() {
        let ink = Paths::without_spawn();
        let bytes = drawing_vma(&ink, [0, 0], Some((Vec2::ZERO, Vec2::new(-0.5, 1.0)))).unwrap();
        let strokes = vimmer_script::decode_vma(&bytes, 1).unwrap();
        assert_eq!(strokes[0].start, [0, 2]);
        assert_eq!(strokes[0].end(), [1, 0]);
        let source = vimmer_script::decompile_vma(&bytes).unwrap();
        assert_eq!(vimmer_script::compile_vms(&source).unwrap(), bytes);
        let mut settled = Paths::without_spawn();
        settled.record_exact(crate::world::Position::default(), [-1, 2], 1.0);
        assert_eq!(drawing_vma(&settled, [0, 0], None).unwrap(), bytes);
        assert_eq!(
            settled.segments([0, 0], [-2, 2, -2, 2]),
            [(Vec2::new(-0.5, 1.0), Vec2::ZERO)]
        );
    }

    #[test]
    fn vma_allows_large_drawings_and_keeps_svg_available_past_the_stroke_limit() {
        let mut ink = Paths::without_spawn();
        for x in 0..3000 {
            ink.dot([x, 0], Vec2::ZERO);
        }
        let bytes = drawing_vma(&ink, [0, 0], None).unwrap();
        assert!(bytes.len() > 8192);
        vimmer_script::validate_mint_vma(
            &bytes,
            vimmer_script::BROWSER_VMA_BYTES,
            vimmer_script::BROWSER_VMA_STROKES,
        )
        .unwrap();

        for x in 3000..=vimmer_script::BROWSER_VMA_STROKES {
            ink.dot([x as i64, 0], Vec2::ZERO);
        }
        assert!(matches!(
            drawing_vma(&ink, [0, 0], None),
            Err(DraftError::Note(message)) if message.contains("too many strokes or bytes")
        ));
        assert!(drawing_svg(&ink, [0, 0], None).is_some());
    }

    #[test]
    fn svg_contains_offscreen_ink_fractional_tips_stamps_and_growing_ink() {
        let origin = [i64::MAX - 3000, i64::MIN + 30];
        let far = origin.map(|v| v + 2000);
        let mut ink = Paths::without_spawn();
        assert!(drawing_svg(&ink, origin, None).is_none());
        ink.record(far, [1, 0]);
        ink.record_exact(Position::whole(origin).advance([1, 1]), [1, 0], 1.0);
        ink.record_progress(origin, [0, 1], 0.25);
        ink.record_progress([origin[0], origin[1] + 1], [0, -1], 0.25);
        ink.dot(far, Vec2::new(0.25, 0.5));
        let svg = drawing_svg(&ink, origin, Some((Vec2::ZERO, Vec2::new(-0.5, 0.0)))).unwrap();
        assert!(
            svg.contains("viewBox=\"-0.875 -2000.875 2002.25 2001.25\""),
            "{svg}"
        );
        for mark in [
            "M2000 -2000L2001 -2000",
            "M0.5 -0.5L1 -0.5",
            "M0 -0L0 -0.25",
            "M0 -0.75L0 -1",
            "cx=\"2000.25\" cy=\"-2000.5\"",
            "M0 -0L-0.5 -0",
        ] {
            assert!(svg.contains(mark), "missing {mark}: {svg}");
        }
        ink.clear();
        assert!(drawing_svg(&ink, origin, None).is_none());
    }
}
