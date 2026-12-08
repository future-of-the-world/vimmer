//! Reconstruct geometry, not the original pen path. Verified against the actual motion compiler.
use crate::{
    AXES, MAX_COUNTER, MAX_TEXT_BYTES, Point, Stroke, canonical_strokes, compile_vms,
    encode_strokes,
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

// Take unused strokes that meet the pen before starting a new trail. Store
// each non-dot at both ends so the route can draw it in either direction.
fn chained(strokes: &[Stroke]) -> impl Iterator<Item = (Stroke, bool)> + '_ {
    let mut endpoints = Vec::new();
    for (i, s) in strokes.iter().enumerate() {
        endpoints.push((s.start, i));
        if s.len != 0 {
            endpoints.push((s.end(), i));
        }
    }
    // Break ties at a shared endpoint in canonical stroke order.
    endpoints.sort_unstable();

    let mut used = vec![false; strokes.len()];
    let mut next = 0;
    let mut pos = None;
    std::iter::from_fn(move || {
        let continuation = pos.and_then(|p| {
            let first = endpoints.partition_point(|&(point, _)| point < p);
            endpoints[first..]
                .iter()
                .take_while(|&&(point, _)| point == p)
                .find(|&&(_, i)| !used[i])
                .map(|&(_, i)| (i, strokes[i].start != p))
        });
        let (i, backward) = if let Some(edge) = continuation {
            edge
        } else {
            // Restart at the first remaining stroke, including isolated dots.
            while *used.get(next)? {
                next += 1;
            }
            (next, false)
        };
        used[i] = true;
        let s = strokes[i];
        pos = Some(if backward { s.start } else { s.end() });
        Some((s, backward))
    })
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
        let direction = AXES[s.axis].map(|d| if backward { -d } else { d });
        movement(&mut out, s.len, direction)?;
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
    let strokes = canonical_strokes(bytes, usize::MAX)?;
    let target = encode_strokes(&strokes);
    let baseline = redraw(strokes.iter().copied().map(|s| (s, false)));
    // Chaining is greedy. Keep the canonical-order redraw if chaining costs
    // more, makes no improvement, or doesn't compile to the same picture.
    if let Ok(candidate) = redraw(chained(&strokes))
        && !baseline
            .as_ref()
            .is_ok_and(|out| out.len() <= candidate.len())
        && compile_vms(&candidate).is_ok_and(|bytes| bytes == target)
    {
        return Ok(candidate);
    }
    let out = baseline?;
    if compile_vms(&out).map_err(|_| "generated invalid Vimmerscript")? != target {
        return Err("cannot redraw this picture exactly from the origin");
    }
    Ok(out)
}
