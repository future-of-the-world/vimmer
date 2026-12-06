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
    let mut segment = |a: Point, b: Point| {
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
    if !ink.hide_spawn {
        let spawn = origin.map(|n| n.wrapping_neg() as f64);
        segment(spawn, spawn);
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

    enum Export {
        Pending,
        Ready(String),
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
    pub fn take_canvas_export() -> Option<String> {
        match EXPORT.with_borrow_mut(|state| state.take_if(|job| matches!(job, Export::Ready(_)))) {
            Some(Export::Ready(svg)) => Some(svg),
            _ => None,
        }
    }

    pub(crate) fn snapshot(game: Res<Game>, motion: Res<Motion>) {
        if EXPORT.with_borrow(|state| !matches!(state, Some(Export::Pending))) {
            return;
        }
        let svg = (game.mode == Mode::Canvas && !game.transitioning())
            .then(|| drawing_svg(&motion.ink, motion.cell, motion.trace_tip(motion.cell)))
            .flatten();
        EXPORT.replace(Some(Export::Ready(svg.unwrap_or_default())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::Position;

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
