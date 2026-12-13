//! Shared Canvas and CLI ink geometry in cells.
use crate::{art, motion::CELL};
use std::fmt::Write;

type Point = [f64; 2];

pub(crate) fn draw(visit: impl FnOnce(&mut dyn FnMut(Point, Point))) -> Option<String> {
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
    visit(&mut segment);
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
