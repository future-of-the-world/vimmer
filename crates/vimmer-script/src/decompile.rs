//! Reconstruct geometry, not the original pen path. Verified against the actual motion compiler.
use crate::{
    AXES, MAX_COUNTER, MAX_TEXT_BYTES, Point, canonical_strokes, compile_vms, encode_strokes,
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

pub fn decompile_vma(bytes: &[u8]) -> Result<String, &'static str> {
    let strokes = canonical_strokes(bytes, usize::MAX)?;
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
    if compile_vms(&out).map_err(|_| "generated invalid Vimmerscript")? != encode_strokes(&strokes)
    {
        return Err("cannot redraw this picture exactly from the origin");
    }
    Ok(out)
}
