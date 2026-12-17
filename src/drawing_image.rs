//! Render the same drawing and recoverable WebP on desktop and Canvas.
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};
use std::io::Cursor;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(crate) const SIZE: u32 = 512;
#[cfg(test)]
#[path = "../crates/vimmer-webp/src/hairline.rs"]
mod hairline;
type Renderer = fn(&usvg::Tree, tiny_skia::Transform, tiny_skia::Pixmap) -> RgbaImage;

pub(crate) fn webp(bytes: &[u8]) -> Result<Vec<u8>> {
    webp_with(bytes, render_svg)
}

pub(crate) fn webp_with(bytes: &[u8], render: Renderer) -> Result<Vec<u8>> {
    let image = raster(&drawing_svg(bytes)?, render)?;
    embed(encode_rgba(image, ImageFormat::WebP)?, bytes)
}

pub(crate) fn drawing_svg(bytes: &[u8]) -> Result<String> {
    let strokes = vimmer_script::decode_vma(bytes, 100_000)?;
    let svg = crate::ink_svg::draw(|segment| {
        // VMA coordinates count half-cells. Keep large coordinates local for rasterization.
        let origin = strokes.first().map_or([0, 0], |s| s.start);
        let local =
            |p: vimmer_script::Point| std::array::from_fn(|i| (p[i] - origin[i]) as f64 / 2.0);
        for stroke in strokes {
            segment(local(stroke.start), local(stroke.end()));
        }
    })
    .ok_or("cannot export an empty drawing")?;
    Ok(svg)
}

fn raster(svg: &str, render: Renderer) -> Result<RgbaImage> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = SIZE as f32 / w.max(h);
    let center = |extent| (SIZE as f32 - extent * scale) / 2.0;
    let transform = tiny_skia::Transform::from_row(scale, 0., 0., scale, center(w), center(h));
    let pixmap = tiny_skia::Pixmap::new(SIZE, SIZE).ok_or("could not allocate raster")?;
    Ok(render(&tree, transform, pixmap))
}

fn render_svg(
    tree: &usvg::Tree,
    transform: tiny_skia::Transform,
    mut pixmap: tiny_skia::Pixmap,
) -> RgbaImage {
    resvg::render(tree, transform, &mut pixmap.as_mut());
    RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let c = pixmap.pixel(x, y).unwrap().demultiply();
        Rgba([c.red(), c.green(), c.blue(), c.alpha()])
    })
}

pub(crate) fn encode(svg: &str, format: ImageFormat) -> Result<Vec<u8>> {
    encode_rgba(raster(svg, render_svg)?, format)
}

fn encode_rgba(rgba: RgbaImage, format: ImageFormat) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba).write_to(&mut out, format)?;
    Ok(out.into_inner())
}

const TAG: &[u8; 4] = b"VMA ";

fn embed(mut image: Vec<u8>, vma: &[u8]) -> Result<Vec<u8>> {
    // The encoder produces a simple lossless file. Use extended WebP for
    // extra chunks, retaining the original VP8L frame and its alpha channel.
    if image.get(12..16) != Some(b"VP8L") {
        return Err("expected lossless WebP frame".into());
    }
    let extent = (SIZE - 1).to_le_bytes();
    let mut extended = [0; 18];
    extended[..4].copy_from_slice(b"VP8X");
    extended[4] = 10; // VP8X payload length, little endian
    extended[8] = 0x10; // alpha
    extended[12..15].copy_from_slice(&extent[..3]);
    extended[15..18].copy_from_slice(&extent[..3]);
    image.splice(12..12, extended);
    image.extend_from_slice(TAG);
    image.extend_from_slice(&u32::try_from(vma.len())?.to_le_bytes());
    image.extend_from_slice(vma);
    if vma.len() % 2 == 1 {
        image.push(0);
    }
    let size = u32::try_from(image.len() - 8)?;
    image[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(image)
}

#[cfg(not(target_arch = "wasm32"))]
fn length(bytes: &[u8]) -> usize {
    u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn extract(image: &[u8]) -> Result<Option<&[u8]>> {
    use image::{ImageDecoder, codecs::webp::WebPDecoder};
    if !image.starts_with(b"RIFF") || image.get(8..12) != Some(b"WEBP") {
        return Ok(None);
    }
    let mut chunks = image[12..]
        .get(..length(image).saturating_sub(4))
        .ok_or("truncated WebP container")?;
    let mut found = None;
    while !chunks.is_empty() {
        let header = chunks.get(..8).ok_or("truncated WebP chunk header")?;
        let size = length(header);
        let payload = &chunks[8..];
        let (data, rest) = payload
            .split_at_checked(size)
            .ok_or("truncated WebP chunk")?;
        chunks = rest.get(size % 2..).ok_or("missing WebP chunk padding")?;
        if &header[..4] == TAG {
            if found.is_some() {
                return Err("duplicate WebP VMA chunk".into());
            }
            if size > crate::motion::vma::MAX_BINARY {
                return Err("embedded VMA too large".into());
            }
            found = Some(data);
        }
    }
    let Some(bytes) = found else { return Ok(None) };
    // Editors can preserve unknown chunks even after changing the pixels.
    // Never silently substitute unrelated strokes for the visible drawing.
    let decoder = WebPDecoder::new(Cursor::new(image))?;
    if decoder.has_animation() || decoder.dimensions() != (SIZE, SIZE) {
        return Err("unexpected WebP preview dimensions or animation".into());
    }
    let pixels = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
    let svg = drawing_svg(bytes).map_err(|e| format!("invalid embedded VMA: {e}"))?;
    if raster(&svg, render_svg)? != pixels {
        return Err("embedded VMA does not match preview; use --fit to import pixels".into());
    }
    Ok(Some(bytes))
}
