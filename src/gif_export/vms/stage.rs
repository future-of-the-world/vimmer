use super::super::{MAX_SIDE, PALETTE_STEPS, shade};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};
use vimmer_script::Point;

type Rgb = [u8; 3];
const PAPER: Rgb = [0xd4, 0xd6, 0xd1];
const GRID: Rgb = [0xc8, 0xca, 0xc5];
const INK: Rgb = [0x30, 0x35, 0x32];
// Colors from the embedded Vimmy SVG, retained even in the limited GIF palette.
const FACE: [Rgb; 3] = [[0xe5, 0xe8, 0xdc], [0x24, 0x2b, 0x26], [0xbb, 0xc5, 0xb1]];
const VIMMY: &str = include_str!("../../../assets/vimmy.svg");
const PADDING: f64 = 12.0;

pub(super) struct Stage {
    pub width: u16,
    pub height: u16,
    pub scale: f64,
    min: Point,
    radius: f64,
    grid: Vec<u8>,
    palette: Vec<Rgb>,
    actors: Vec<Pixmap>,
}

impl Stage {
    pub fn new(min: Point, max: Point, radius: f64) -> Result<Self, Box<dyn std::error::Error>> {
        let [w, h] = std::array::from_fn(|i| (max[i] - min[i]) as f64 + 2.0 * radius);
        let scale = (f64::from(MAX_SIDE) - 2.0 * PADDING) / w.max(h);
        let dimension = |length: f64| {
            (length * scale + 2.0 * PADDING)
                .ceil()
                .min(f64::from(MAX_SIDE)) as u16
        };
        let (width, height) = (dimension(w), dimension(h));
        let palette: Vec<_> = [PAPER, GRID]
            .into_iter()
            .flat_map(|paper| {
                (0..=PALETTE_STEPS).map(move |alpha| {
                    std::array::from_fn(|i| {
                        let a = u16::from(alpha);
                        ((u16::from(paper[i]) * (15 - a) + u16::from(INK[i]) * a + 7) / 15) as u8
                    })
                })
            })
            .chain(FACE)
            .collect();
        let mut stage = Self {
            width,
            height,
            scale,
            min,
            radius,
            grid: Vec::new(),
            palette,
            actors: Vec::new(),
        };
        let origin = stage.project([0, 0]);
        // Keep the grid on whole Vimmer cells. Skip subdivisions when they
        // would be so dense that the GIF turns into a moiré pattern.
        let mut spacing = 2.0 * scale;
        while spacing < 9.0 {
            spacing *= 2.0;
        }
        let near_line = |pixel: u16, offset: f64| {
            let phase = (f64::from(pixel) + 0.5 - offset).rem_euclid(spacing);
            phase.min(spacing - phase) < 0.5
        };
        let columns: Vec<_> = (0..width).map(|x| near_line(x, origin[0])).collect();
        for y in 0..height {
            let row = near_line(y, origin[1]);
            stage
                .grid
                .extend(columns.iter().map(|&col| if row || col { 16 } else { 0 }));
        }
        // At full-picture scale the live actor can be smaller than a pixel.
        // Keep the face readable without letting it dominate small drawings.
        let diameter = (2.0 * radius * scale).clamp(16.0, 42.0);
        for dy in -1..=1 {
            for dx in -1..=1 {
                stage.actors.push(actor(diameter, dx, dy)?);
            }
        }
        Ok(stage)
    }

    pub fn project(&self, [x, y]: Point) -> [f64; 2] {
        let coords = [x, -y];
        std::array::from_fn(|i| {
            PADDING + ((coords[i] - self.min[i]) as f64 + self.radius) * self.scale
        })
    }

    pub fn palette(&self) -> &[u8] {
        self.palette.as_flattened()
    }

    pub fn paint(&self, frame: &mut [u8], ink: &Pixmap) {
        for ((pixel, source), grid) in frame.iter_mut().zip(ink.pixels()).zip(&self.grid) {
            *pixel = grid + shade(source.alpha());
        }
    }

    pub fn paint_actor(&self, frame: &mut [u8], center: [f32; 2], direction: Point, opacity: f32) {
        let dx = direction[0].signum();
        let dy = -direction[1].signum();
        let actor = &self.actors[((dy + 1) * 3 + dx + 1) as usize];
        let [w, h] = [i32::from(self.width), i32::from(self.height)];
        let side = actor.width() as i32;
        if center[0] < -(side as f32)
            || center[0] > (w + side) as f32
            || center[1] < -(side as f32)
            || center[1] > (h + side) as f32
        {
            return;
        }
        let [left, top] = center.map(|v| v.round() as i32 - side / 2);
        for (row, pixels) in actor.pixels().chunks_exact(side as usize).enumerate() {
            let y = top + row as i32;
            if !(0..h).contains(&y) {
                continue;
            }
            for (col, color) in pixels.iter().enumerate() {
                let x = left + col as i32;
                if color.alpha() == 0 || !(0..w).contains(&x) {
                    continue;
                }
                let index = &mut frame[(y * w + x) as usize];
                let bg = self.palette[usize::from(*index)];
                let fg = [color.red(), color.green(), color.blue()];
                let alpha = f32::from(color.alpha()) / 255.0 * opacity;
                // Tiny-skia RGB is premultiplied, so scale it only by the fade.
                let rgb = std::array::from_fn(|i| {
                    (f32::from(fg[i]) * opacity + f32::from(bg[i]) * (1.0 - alpha)).round() as u8
                });
                *index = self.closest(rgb);
            }
        }
    }

    fn closest(&self, rgb: Rgb) -> u8 {
        self.palette
            .iter()
            .enumerate()
            .min_by_key(|(_, color)| {
                rgb.into_iter()
                    .zip(**color)
                    .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2))
                    .sum::<u32>()
            })
            .expect("GIF palette is nonempty")
            .0 as u8
    }
}

fn actor(diameter: f64, dx: i32, dy: i32) -> Result<Pixmap, Box<dyn std::error::Error>> {
    // Same subtle face-only lean as the live app, in the SVG's world units.
    let face = format!(
        r#"id="vimmy-face" transform="translate({} {})""#,
        f64::from(dx) * 1.5,
        f64::from(dy) * 1.2
    );
    let svg = VIMMY.replacen(r#"id="vimmy-face""#, &face, 1);
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default())?;
    // The original viewBox has eight world units of transparent padding on each side.
    let side = (diameter * 76.0 / 60.0).ceil() as u32;
    let mut sprite = Pixmap::new(side, side).ok_or("Invalid Vimmy sprite size")?;
    let scale = side as f32 / tree.size().width();
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut sprite.as_mut(),
    );
    Ok(sprite)
}
