use super::{MAX_SIDE, encode, shade};
use crate::{art::INK_RADIUS, motion::CELL};
use resvg::tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};
use std::{error::Error, path::Path};
use vimmer_script::{Diagnostic, Point, Step};

const MAX_MOVES: usize = 100_000;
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
        let [x, y] = std::array::from_fn(|i| (step.to[i] - step.from[i]) as f64);
        // Match preview pacing: longer moves get more time, but not enough
        // to drown out small details in the rest of the drawing.
        total += 1.0 + (x.hypot(y) / 8.0).min(3.0);
        steps.push((step, total));
    })
    .map_err(|error| error.render(&name, source))?;
    if min[0] > max[0] {
        return Err("Vimmerscript has no ink to export".into());
    }
    let [w, h] = std::array::from_fn(|i| (max[i] - min[i]) as f64 + 2.0 * RADIUS);
    let scale = f64::from(MAX_SIDE) / w.max(h);
    let dimension = |length: f64| (length * scale).ceil().clamp(1.0, f64::from(MAX_SIDE)) as u16;
    let (width, height) = (dimension(w), dimension(h));
    let project = |[x, y]: Point| {
        let coords = [x, -y];
        std::array::from_fn(|i| (((coords[i] - min[i]) as f64 + RADIUS) * scale) as f32)
    };
    let paint = Paint::default();
    let radius = (RADIUS * scale) as f32;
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
            let tip: [f32; 2] = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * portion);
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
    Ok(encode(width, height, seconds, |frame, progress| {
        let time = total * progress;
        while let Some(&(step, end)) = steps.get(i) {
            if end > time {
                break;
            }
            draw(&mut settled, step, 1.0);
            i += 1;
            start = end;
        }
        let mut image = &settled;
        if let Some(&(step, end)) = steps.get(i)
            && step.ink != 0
        {
            preview.data_mut().copy_from_slice(settled.data());
            draw(&mut preview, step, ((time - start) / (end - start)) as f32);
            image = &preview;
        }
        for (pixel, source) in frame.iter_mut().zip(image.pixels()) {
            *pixel = shade(source.alpha());
        }
    })?)
}
