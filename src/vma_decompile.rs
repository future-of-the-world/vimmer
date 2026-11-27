//! Reconstruct geometry, not the original pen path. Verified against the actual motion compiler.
use super::*;
use crate::command;
use crate::motion::MAX_COUNTER;
use bevy::prelude::Vec2;

// A charge moves at most MAX_COUNTER cells; VMA lengths are in half-cells.
fn movement(out: &mut String, mut halves: i64, direction: Point) -> Result<(), &'static str> {
    while halves > 0 {
        let step = halves.min(2 * i64::from(MAX_COUNTER)) as u32;
        command::write_charge(out, step.div_ceil(2));
        if step % 2 == 1 {
            out.push('f');
        }
        command::write_direction(out, Vec2::new(direction[0] as f32, direction[1] as f32));
        if out.len() >= command::MAX_TEXT_BYTES {
            return Err("decompiled script exceeds Vimmerscript size limit");
        }
        halves -= i64::from(step);
    }
    Ok(())
}

pub(super) fn script(bytes: &[u8]) -> Result<String, &'static str> {
    let mut picture = Picture::default();
    for stroke in decode(bytes)? {
        if stroke.len == 0 {
            picture.dots.insert(stroke.start);
        } else {
            picture.line(stroke.start, stroke.end());
        }
    }
    let strokes = picture.finish()?;
    // Treat the pen origin as the first ink point, not the bounding-box corner.
    // Traveling from an empty corner would introduce an unwanted dot there.
    let mut pos = strokes.first().map_or([0, 0], |stroke| stroke.start);
    let mut out = String::new();
    for s in &strokes {
        if pos != s.start {
            // A single reversed cycle marks the two ends, never the corner between axes.
            out.push_str("'g");
            for (axis, (a, b)) in pos.into_iter().zip(s.start).enumerate() {
                let delta = b - a;
                let mut direction = [0; 2];
                direction[axis] = delta.signum();
                movement(&mut out, delta.abs(), direction)?;
            }
            out.push('g');
        }
        movement(&mut out, s.len, AXES[s.axis])?;
        pos = s.end();
    }
    // When the origin is the only dot there was neither travel nor drawing.
    if out.is_empty() && !strokes.is_empty() {
        out.push_str("'glhg");
    }
    out.push('\n');
    if compile(&out).map_err(|_| "generated invalid Vimmerscript")? != encode(&strokes) {
        return Err("cannot redraw this picture exactly from the origin");
    }
    Ok(out)
}
