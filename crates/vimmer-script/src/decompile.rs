//! Reconstruct geometry, not the original pen path. Verified against the actual motion compiler.
use std::cmp::Reverse;

use crate::{
    MAX_COUNTER, MAX_TEXT_BYTES, Point, Stroke, canonical_strokes, compile_vms, encode_strokes,
};

pub fn write_charge(text: &mut String, charge: u32) {
    let mut extra = charge - 1;
    for (letter, amount) in [('d', 5), ('s', 3), ('a', 1)] {
        while extra >= amount {
            text.push(letter);
            extra -= amount;
        }
    }
}

pub fn write_direction(text: &mut String, x: f32, y: f32) {
    let diagonal = x != 0.0 && y != 0.0;
    if diagonal {
        text.push('(');
    }
    for (active, letter) in [
        (x < 0.0, 'h'),
        (y < 0.0, 'j'),
        (y > 0.0, 'k'),
        (x > 0.0, 'l'),
    ] {
        if active {
            text.push(letter);
        }
    }
    if diagonal {
        text.push(')');
    }
}

// A charge moves at most MAX_COUNTER cells; VMA lengths are in half-cells.
fn movement(out: &mut String, mut halves: i64, direction: Point) -> Result<(), &'static str> {
    while halves > 0 {
        let step = halves.min(2 * i64::from(MAX_COUNTER)) as u32;
        write_charge(out, step.div_ceil(2));
        if step % 2 == 1 {
            out.push('f');
        }
        write_direction(out, direction[0] as f32, direction[1] as f32);
        if out.len() >= MAX_TEXT_BYTES {
            return Err("decompiled script exceeds Vimmerscript size limit");
        }
        halves -= i64::from(step);
    }
    Ok(())
}

fn top_down(strokes: &mut [Stroke]) -> impl Iterator<Item = (Stroke, bool)> + '_ {
    // VMA y increases upwards. Alternate direction on each half-cell row
    // from the top of the ink, like the image converter's raster scan.
    let top = strokes
        .iter()
        .map(|s| s.start[1].max(s.end()[1]))
        .max()
        .unwrap_or(0);
    let right_to_left = move |y| (top - y) % 2 == 1;
    let backward = move |s: Stroke| match s.delta[1] {
        0 => right_to_left(s.start[1]),
        dy => dy > 0, // Start verticals and diagonals at their upper endpoint.
    };
    strokes.sort_unstable_by_key(|&s| {
        let [x, y] = if backward(s) { s.end() } else { s.start };
        (Reverse(y), if right_to_left(y) { -x } else { x }, s)
    });
    strokes.iter().map(move |&s| (s, backward(s)))
}

fn redraw(route: impl Iterator<Item = (Stroke, bool)>) -> Result<String, &'static str> {
    // Implicitly start at the first ink point. Traveling from the bounding-box
    // corner could introduce an unwanted dot.
    let mut pos: Option<Point> = None;
    let mut out = String::new();
    for (s, backward) in route {
        let (start, end) = if backward {
            (s.end(), s.start)
        } else {
            (s.start, s.end())
        };
        if let Some(from) = pos
            && from != start
        {
            // A single reversed cycle marks the two ends, never the corner between axes.
            out.push_str("'g");
            for (axis, (a, b)) in from.into_iter().zip(start).enumerate() {
                let delta = b - a;
                let mut direction = [0; 2];
                direction[axis] = delta.signum();
                movement(&mut out, delta.abs(), direction)?;
            }
            out.push('g');
        }
        let [dx, dy] = s.delta.map(i64::abs);
        let len = dx.max(dy);
        let direction = s
            .delta
            .map(|d| if backward { -d.signum() } else { d.signum() });
        movement(&mut out, len, direction)?;
        pos = Some(end);
    }
    // When the origin is the only dot there was neither travel nor drawing.
    if out.is_empty() && pos.is_some() {
        out.push_str("'glhg");
    }
    out.push('\n');
    Ok(out)
}

pub fn decompile_vma(bytes: &[u8]) -> Result<String, &'static str> {
    let mut strokes = canonical_strokes(bytes, usize::MAX)?;
    if strokes.iter().any(|s| {
        let [dx, dy] = s.delta.map(i64::abs);
        dx != 0 && dy != 0 && dx != dy
    }) {
        return Err("off-axis stroke cannot be represented in current Vimmerscript");
    }
    let target = encode_strokes(&strokes);
    let out = redraw(top_down(&mut strokes))?;
    if compile_vms(&out).map_err(|_| "generated invalid Vimmerscript")? != target {
        return Err("cannot redraw this picture exactly from the origin");
    }
    Ok(out)
}
