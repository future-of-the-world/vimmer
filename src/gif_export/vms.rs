mod stage;

use super::encode;
use crate::{
    art::INK_RADIUS,
    motion::{CELL, smoothstep, travel_seconds_fractional},
};
use resvg::tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};
use stage::Stage;
use std::{error::Error, path::Path};
use vimmer_script::{Diagnostic, Point, Step};

const MAX_MOVES: usize = 100_000;
const FRAME_DELAY: u16 = 5;
// The script walker uses half-cell coordinates; live ink uses world units.
const RADIUS: f64 = (2.0 * INK_RADIUS / CELL) as f64;

pub(crate) fn from_vms(
    input: &[u8],
    path: Option<&Path>,
    seconds: u16,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let name = path.map_or_else(|| "<stdin>".into(), Path::to_string_lossy);
    let source = std::str::from_utf8(input).map_err(|error| {
        let offset = error.valid_up_to();
        let prefix = std::str::from_utf8(&input[..offset]).expect("valid UTF-8 prefix");
        Diagnostic::new("source is not valid UTF-8", offset..offset, None).render(&name, prefix)
    })?;
    let mut steps = Vec::new();
    let mut total = 0.0;
    let mut min = [i64::MAX; 2];
    let mut max = [i64::MIN; 2];
    let mut include = |[x, y]: Point| {
        for (i, coord) in [x, -y].into_iter().enumerate() {
            min[i] = min[i].min(coord);
            max[i] = max[i].max(coord);
        }
    };
    vimmer_script::trace(source, MAX_MOVES, |step| {
        if step.ink & 3 != 0 {
            include(step.from);
        }
        if step.ink & 5 != 0 {
            include(step.to);
        }
        let delta = std::array::from_fn(|i| step.to[i] - step.from[i]);
        total += f64::from(travel_seconds_fractional(delta));
        steps.push((step, total));
    })
    .map_err(|error| error.render(&name, source))?;
    if min[0] > max[0] {
        return Err("Vimmerscript has no ink to export".into());
    }
    let stage = Stage::new(min, max, RADIUS)?;
    let (width, height) = (stage.width, stage.height);
    let project = |point| stage.project(point).map(|v| v as f32);
    let tip_at = |step: Step, portion: f32| {
        let from = project(step.from);
        let to = project(step.to);
        std::array::from_fn(|i| from[i] + (to[i] - from[i]) * portion)
    };
    let paint = Paint::default();
    let radius = (RADIUS * stage.scale) as f32;
    let stroke = Stroke {
        width: radius * 2.0,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    let dot = |image: &mut Pixmap, [x, y]: [f32; 2]| {
        if let Some(path) = PathBuilder::from_circle(x, y, radius) {
            image.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    };
    let draw = |image: &mut Pixmap, step: Step, portion: f32| {
        if step.ink == 0 {
            return;
        }
        let from = project(step.from);
        let to = project(step.to);
        if step.ink & 1 != 0 && portion > 0.0 {
            let tip = tip_at(step, portion);
            if from == tip {
                dot(image, from);
            } else {
                let mut path = PathBuilder::new();
                path.move_to(from[0], from[1]);
                path.line_to(tip[0], tip[1]);
                if let Some(path) = path.finish() {
                    image.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        if step.ink & 2 != 0 {
            dot(image, from);
        }
        if step.ink & 4 != 0 && portion == 1.0 {
            dot(image, to);
        }
    };
    let mut settled = Pixmap::new(u32::from(width), u32::from(height)).ok_or("Invalid GIF size")?;
    let mut preview = settled.clone();
    let mut i = 0;
    let mut start = 0.0;
    // Keep live cadence unless the script needs to speed up to fit the loop.
    // A short script holds the finished drawing instead of stretching the moves.
    let frame_seconds = f64::from(FRAME_DELAY) / 100.0;
    let reveal_frames = ((total / frame_seconds).ceil() as u16).min(seconds * 80 / FRAME_DELAY);
    let playback_span = total.max(f64::from(reveal_frames) * frame_seconds);
    Ok(encode(
        width,
        height,
        seconds,
        FRAME_DELAY,
        reveal_frames,
        stage.palette(),
        |frame, progress| {
            let time = playback_span * progress;
            while let Some(&(step, end)) = steps.get(i) {
                if end > time {
                    break;
                }
                draw(&mut settled, step, 1.0);
                i += 1;
                start = end;
            }
            if let Some(&(step, end)) = steps.get(i) {
                let portion = smoothstep(((time - start) / (end - start)) as f32);
                if step.ink != 0 {
                    preview.data_mut().copy_from_slice(settled.data());
                    draw(&mut preview, step, portion);
                    stage.paint(frame, &preview);
                } else {
                    stage.paint(frame, &settled);
                }
                let direction = std::array::from_fn(|i| step.to[i] - step.from[i]);
                stage.paint_actor(frame, tip_at(step, portion), direction);
            } else {
                // Unlike paint strokes, the avatar is never baked into the ink.
                stage.paint(frame, &settled);
            }
        },
    )?)
}
