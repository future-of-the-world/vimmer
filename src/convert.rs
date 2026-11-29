//! Shared still-image conversion for the CLI and canvas clipboard.
mod svg;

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
    fit: (u32, u32),
    pub threshold: u8,
    #[cfg(not(target_arch = "wasm32"))]
    pub csv: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            fit: (180, 180),
            threshold: 139,
            #[cfg(not(target_arch = "wasm32"))]
            csv: false,
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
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
        Ok(ImageFormat::Bmp) => decode(BmpDecoder::new(input)?, limits, clipboard),
        Ok(ImageFormat::Pnm) => decode(PnmDecoder::new(input)?, limits, clipboard),
        _ if clipboard => Err("unsupported clipboard image format".into()),
        _ => Err(
            "expected SVG, JPEG, still PNG, BMP, or Netpbm; for a CSV stream, use --format csv"
                .into(),
        ),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_csv(bytes: &[u8]) -> Result<GrayImage> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    if bytes.is_empty() {
        return Err("CSV input has no pixels".into());
    }

    let mut width = 0usize;
    let mut height = 0usize;
    let mut pixels = Vec::new();
    for row in bytes.split(|&byte| byte == b'\n') {
        height += 1;
        let mut columns = 0;
        for field in row.split(|&byte| byte == b',') {
            columns += 1;
            if width != 0 && columns > width {
                return Err(format!(
                    "CSV row {height}, column {columns}: extra field (expected {width} columns)"
                )
                .into());
            }
            let field = field.trim_ascii();
            // Accept spreadsheet-style quoting. A valid field cannot contain a comma or newline.
            let field = field
                .strip_prefix(b"\"")
                .and_then(|field| field.strip_suffix(b"\""))
                .unwrap_or(field)
                .trim_ascii();
            let value = std::str::from_utf8(field)
                .ok()
                .filter(|field| field.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|field| field.parse::<u8>().ok())
                .ok_or_else(|| {
                    format!("CSV row {height}, column {columns}: expected an integer from 0 to 255")
                })?;
            pixels.push(value);
        }
        if width == 0 {
            width = columns;
        } else if columns < width {
            return Err(format!(
                "CSV row {height}, column {}: missing field (expected {width} columns)",
                columns + 1
            )
            .into());
        }
    }
    GrayImage::from_raw(u32::try_from(width)?, u32::try_from(height)?, pixels)
        .ok_or_else(|| "invalid CSV image dimensions".into())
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
    if options.csv {
        render_gray(&decode_csv(bytes)?, options)
    } else {
        render_encoded(bytes, options, false)
    }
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
    fn long_raster_span_uses_one_move() {
        let mut source = String::new();
        movement(&mut source, -4001, 'h', 'l');
        let mut endpoints = Vec::new();
        vimmer_script::trace(&source, 1, |step| endpoints.push(step.to)).unwrap();
        assert_eq!(endpoints, [[-4001, 0]]);
    }
}
