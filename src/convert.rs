//! Shared still-image conversion for the CLI and canvas clipboard.
mod svg;
pub(crate) mod text;

use crate::command;
use image::{
    DynamicImage, GrayImage, ImageDecoder, ImageFormat, Limits,
    codecs::{bmp::BmpDecoder, jpeg::JpegDecoder, png::PngDecoder, pnm::PnmDecoder},
    imageops::{FilterType, resize},
};
use std::{error::Error, io::Cursor};
pub(crate) use svg::{MAX_SVG_BYTES, looks_like_svg};

pub(crate) type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX_CLIPBOARD_PIXELS: u64 = 16_777_216;
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) const MAX_CLIPBOARD_BYTES: usize = 64 << 20;

pub(crate) struct Options {
    pub fit: (u32, u32),
    pub threshold: u8,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            fit: (180, 180),
            threshold: 139,
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn parse_fit(s: &str) -> Result<(u32, u32)> {
    let (a, b) = s.split_once('x').ok_or("expected --fit WIDTHxHEIGHT")?;
    let (w, h) = (a.parse()?, b.parse()?);
    if w == 0 || h == 0 {
        return Err("--fit dimensions must be positive".into());
    }
    Ok((w, h))
}

fn movement(s: &mut String, delta: i64, negative: char, positive: char) {
    let mut halves = u32::try_from(delta.unsigned_abs()).expect("raster delta fits u32");
    while halves > 0 {
        // Unlike the offline compiler, live Canvas caps the charge for each move.
        let step = halves.min(2 * vimmer_script::MAX_COUNTER);
        command::write_charge(s, step.div_ceil(2));
        if step % 2 == 1 {
            s.push('f');
        }
        s.push(if delta < 0 { negative } else { positive });
        halves -= step;
    }
}

fn check_dimensions(width: u32, height: u32, clipboard: bool) -> Result<()> {
    if width == 0 || height == 0 {
        return Err("image dimensions must be positive".into());
    }
    if clipboard && u64::from(width) * u64::from(height) > MAX_CLIPBOARD_PIXELS {
        return Err("clipboard image exceeds the 16 Mi-pixel limit".into());
    }
    Ok(())
}

fn decode(
    mut decoder: impl ImageDecoder,
    mut limits: Limits,
    clipboard: bool,
) -> Result<DynamicImage> {
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height, clipboard)?;
    // Preserve ImageReader's allocation guard when using the format-specific decoders.
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    Ok(DynamicImage::from_decoder(decoder)?)
}

fn decode_still(bytes: &[u8], clipboard: bool) -> Result<DynamicImage> {
    let input = Cursor::new(bytes);
    let limits = Limits::default();
    match image::guess_format(bytes) {
        Ok(ImageFormat::Jpeg) => {
            let mut decoder = JpegDecoder::new(input)?;
            let orientation = decoder.orientation()?;
            let mut image = decode(decoder, limits, clipboard)?;
            image.apply_orientation(orientation);
            Ok(image)
        }
        Ok(ImageFormat::Png) => {
            let decoder = PngDecoder::with_limits(input, limits.clone())?;
            if decoder.is_apng()? {
                return Err("animated PNG (APNG) is not supported; expected a still image".into());
            }
            decode(decoder, limits, clipboard)
        }
        #[cfg(not(target_arch = "wasm32"))]
        Ok(ImageFormat::WebP) => {
            let decoder = image::codecs::webp::WebPDecoder::new(input)?;
            if decoder.has_animation() {
                return Err("animated WebP is not supported; expected a still image".into());
            }
            decode(decoder, limits, clipboard)
        }
        Ok(ImageFormat::Bmp) => decode(BmpDecoder::new(input)?, limits, clipboard),
        Ok(ImageFormat::Pnm) => decode(PnmDecoder::new(input)?, limits, clipboard),
        _ if clipboard => Err("unsupported clipboard image format".into()),
        _ => Err("expected SVG, JPEG, still PNG, still WebP, BMP, or Netpbm".into()),
    }
}

fn flatten(image: DynamicImage) -> GrayImage {
    let im = image.into_luma_alpha8();
    GrayImage::from_fn(im.width(), im.height(), |x, y| {
        let [v, a] = im.get_pixel(x, y).0;
        image::Luma([255 - ((u16::from(255 - v) * u16::from(a) + 127) / 255) as u8])
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn render(bytes: &[u8], options: Options) -> Result<String> {
    render_encoded(bytes, options, false)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn clipboard_rgba(image: image::RgbaImage) -> Result<String> {
    check_dimensions(image.width(), image.height(), true)?;
    let gray = flatten(DynamicImage::ImageRgba8(image));
    render_gray(&gray, Options::default())
}

pub(crate) fn clipboard_encoded(bytes: &[u8]) -> Result<String> {
    render_encoded(bytes, Options::default(), true)
}

fn render_encoded(bytes: &[u8], options: Options, clipboard: bool) -> Result<String> {
    if looks_like_svg(bytes) {
        let grid = svg::rasterize(bytes, &options)?;
        return render_grid(&grid, options.threshold);
    }
    let gray = flatten(decode_still(bytes, clipboard)?);
    render_gray(&gray, options)
}

fn fit_dimensions(width: f64, height: f64, options: &Options) -> Result<(u32, u32)> {
    let scale = (2. * f64::from(options.fit.0) / width).min(2. * f64::from(options.fit.1) / height);
    let dim = |n: f64| (n * scale).round().max(1.) as u32;
    let (w, h) = (dim(width), dim(height));
    if u64::from(w) * u64::from(h) > 4_000_000 {
        return Err("--fit exceeds four million image samples".into());
    }
    Ok((w, h))
}

fn render_gray(gray: &GrayImage, options: Options) -> Result<String> {
    let (w, h) = fit_dimensions(f64::from(gray.width()), f64::from(gray.height()), &options)?;
    let grid = resize(gray, w, h, FilterType::Triangle);
    render_grid(&grid, options.threshold)
}

fn render_grid(grid: &GrayImage, threshold: u8) -> Result<String> {
    let (w, h) = grid.dimensions();
    let mut script = String::new();
    let mut pos = (i64::from(w) / 2, i64::from(h) / 2);
    for (y, row) in grid.rows().enumerate() {
        let mut spans = Vec::new();
        let mut start = None;
        for (x, ink) in row.map(|p| p[0] < threshold).chain([false]).enumerate() {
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
    fn clipboard_and_cli_share_the_180_cell_default() {
        let pixels = image::RgbaImage::from_fn(360, 1, |x, _| {
            image::Rgba([0, 0, 0, if (180..190).contains(&x) { 255 } else { 0 }])
        });
        let mut png = Cursor::new(Vec::new());
        pixels.write_to(&mut png, ImageFormat::Png).unwrap();
        let script = render(png.get_ref(), Options::default()).unwrap();
        // The ten half-cell samples start at the center and draw five cells right.
        assert_eq!(script, "sal\n");
        assert_eq!(clipboard_rgba(pixels).unwrap(), script);
        assert_eq!(clipboard_encoded(png.get_ref()).unwrap(), script);
        let error = clipboard_encoded(b"P5\n4097 4096\n255\n").unwrap_err();
        assert!(error.to_string().contains("clipboard image exceeds"));
    }

    #[test]
    fn clipboard_and_cli_render_the_same_svg() {
        let svg = include_bytes!("../assets/vimmy.svg");
        let script = render(svg, Options::default()).unwrap();
        assert!(!script.trim().is_empty());
        assert_eq!(clipboard_encoded(svg).unwrap(), script);
    }

    #[test]
    fn long_raster_span_respects_the_live_counter_cap() {
        let mut source = String::new();
        movement(&mut source, -4001, 'h', 'l');
        let mut endpoints = Vec::new();
        vimmer_script::trace(&source, 3, |step| endpoints.push(step.to)).unwrap();
        assert_eq!(endpoints, [[-1998, 0], [-3996, 0], [-4001, 0]]);
    }
}
