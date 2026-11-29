use super::Result;
use crate::command;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, Limits,
    codecs::{jpeg::JpegDecoder, png::PngDecoder},
    imageops::{FilterType, resize},
};
use std::io::Cursor;

pub(super) const HELP: &str = "vimmer convert [INPUT [OUTPUT]] [--fit WIDTHxHEIGHT] [--threshold N]\nRead JPEG or still PNG by content and write centered editable Vimmerscript. Apply JPEG EXIF orientation and flatten transparency on white.\n--fit WIDTHxHEIGHT   Bounding box in Vimmer cells; preserve aspect ratio.\n                     Two image samples per cell on each axis (default: 90x90 cells = 180x180 samples).\n--threshold N        Draw samples darker than N, 0..255 (default 139).\nExample: vimmer convert portrait.jpeg | vimmer vms compile - portrait.vma";
pub(super) struct Options {
    fit: (u32, u32),
    pub threshold: u8,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            fit: (90, 90),
            threshold: 139,
        }
    }
}
impl Options {
    pub fn set_fit(&mut self, s: &str) -> Result<()> {
        let (a, b) = s.split_once('x').ok_or("expected --fit WIDTHxHEIGHT")?;
        self.fit = (a.parse()?, b.parse()?);
        if self.fit.0 == 0 || self.fit.1 == 0 {
            return Err("--fit dimensions must be positive".into());
        }
        Ok(())
    }
}
fn movement(s: &mut String, delta: i64, negative: char, positive: char) {
    if delta == 0 {
        return;
    }
    // Grid dimensions are u32 and the raster is limited to four million samples.
    let halves = u32::try_from(delta.unsigned_abs()).expect("raster delta fits u32");
    command::write_charge(s, halves.div_ceil(2));
    if halves % 2 == 1 {
        s.push('f');
    }
    s.push(if delta < 0 { negative } else { positive });
}

fn decode(mut decoder: impl ImageDecoder, mut limits: Limits) -> image::ImageResult<DynamicImage> {
    // Preserve ImageReader's allocation guard when using the format-specific decoders.
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    DynamicImage::from_decoder(decoder)
}

fn decode_still(bytes: &[u8]) -> Result<DynamicImage> {
    let input = Cursor::new(bytes);
    let limits = Limits::default();
    match image::guess_format(bytes) {
        Ok(ImageFormat::Jpeg) => {
            let mut decoder = JpegDecoder::new(input)?;
            let orientation = decoder.orientation()?;
            let mut image = decode(decoder, limits)?;
            image.apply_orientation(orientation);
            Ok(image)
        }
        Ok(ImageFormat::Png) => {
            let decoder = PngDecoder::with_limits(input, limits.clone())?;
            if decoder.is_apng()? {
                return Err("animated PNG (APNG) is not supported; expected a still image".into());
            }
            Ok(decode(decoder, limits)?)
        }
        _ => Err("expected JPEG or PNG".into()),
    }
}

pub(super) fn render(bytes: &[u8], options: Options) -> Result<String> {
    let im = decode_still(bytes)?.into_luma_alpha8();
    let gray = image::GrayImage::from_fn(im.width(), im.height(), |x, y| {
        let [v, a] = im.get_pixel(x, y).0;
        image::Luma([255 - ((u16::from(255 - v) * u16::from(a) + 127) / 255) as u8])
    });
    let scale = (2. * f64::from(options.fit.0) / f64::from(im.width()))
        .min(2. * f64::from(options.fit.1) / f64::from(im.height()));
    let dim = |n| (f64::from(n) * scale).round().max(1.) as u32;
    let (w, h) = (dim(im.width()), dim(im.height()));
    if u64::from(w) * u64::from(h) > 4_000_000 {
        return Err("--fit exceeds four million image samples".into());
    }
    let grid = resize(&gray, w, h, FilterType::Triangle);
    let mut script = String::new();
    let mut pos = (i64::from(w) / 2, i64::from(h) / 2);
    for (y, row) in grid.rows().enumerate() {
        let mut spans = Vec::new();
        let mut start = None;
        for (x, ink) in row
            .map(|p| p[0] < options.threshold)
            .chain([false])
            .enumerate()
        {
            match (start, ink) {
                (None, true) => start = Some(x),
                (Some(a), false) => {
                    spans.push((a as i64, x as i64));
                    start = None
                }
                _ => (),
            }
        }
        if y % 2 == 1 {
            spans.reverse();
            for span in &mut spans {
                std::mem::swap(&mut span.0, &mut span.1)
            }
        }
        for (a, b) in spans {
            let y = y as i64;
            // Reverse a whole travel cycle, not each axis: don't mark the corner in the white gap.
            if pos != (a, y) {
                script.push_str("'g");
                movement(&mut script, a - pos.0, 'h', 'l');
                movement(&mut script, y - pos.1, 'k', 'j');
                script.push('g')
            }
            movement(&mut script, b - a, 'h', 'l');
            pos = (b, y);
            if script.len() >= command::MAX_TEXT_BYTES {
                return Err("drawing exceeds Vimmerscript size limit; reduce --fit".into());
            }
        }
    }
    script.push('\n');
    Ok(script)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_raster_span_uses_one_move() {
        let mut source = String::new();
        movement(&mut source, -4001, 'h', 'l');
        let mut endpoints = Vec::new();
        vimmer_script::trace(&source, 1, |step| endpoints.push(step.to)).unwrap();
        assert_eq!(endpoints, [[-4001, 0]]);
    }
}
