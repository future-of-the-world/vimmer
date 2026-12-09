use super::{MAX_TEXT_BYTES, Result, mask_size, render_mask};
use image::{
    GrayImage, Luma,
    imageops::{FilterType, resize},
};
use parley::{FontContext, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
use swash::{
    FontRef,
    scale::{
        Render, ScaleContext, Source,
        image::{Content, Image},
    },
};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn render(input: &[u8], (w, h): (u32, u32)) -> Result<String> {
    if !(1..=512).contains(&w) || !(1..=512).contains(&h) {
        return Err("text --fit dimensions must be in 1–512 cells".into());
    }
    if input.len() > MAX_TEXT_BYTES {
        return Err("text input exceeds 16 KiB".into());
    }
    let source = std::str::from_utf8(input)?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let (w, h) = (w * 2, h * 2);
    let dy = h + h.div_ceil(6);
    let height = source.bytes().filter(|&b| b == b'\n').count() as u32 * dy + h;
    mask_size(1, height)?;
    let mut width = 1;
    let mut tiles = Vec::new();
    let mut fonts = FontContext::new();
    fonts.collection.register_fonts(
        parley::fontique::Blob::new(std::sync::Arc::new(
            include_bytes!("../../../assets/fonts/FiraMono-Regular.ttf").as_slice(),
        )),
        None,
    );
    let mut layout = LayoutContext::new();
    let mut scale = ScaleContext::new();

    for (row, line) in source.split('\n').enumerate() {
        let mut x = 0;
        for symbol in line.graphemes(true) {
            let whitespace = symbol.chars().all(char::is_whitespace);
            if symbol.len() > 128 || (!whitespace && symbol.chars().any(char::is_control)) {
                return Err(format!("Cannot draw text symbol {symbol:?}.").into());
            }
            // A tab advances by four ordinary spaces, each in the same font.
            let sample = if symbol == "\t" { " " } else { symbol };
            let mut builder = layout.ranged_builder(&mut fonts, sample, 1.0, true);
            builder.push_default(StyleProperty::FontSize(h as f32));
            builder.push_default(StyleProperty::FontFamily("sans-serif, Fira Mono".into()));
            let mut shaped: Layout<()> = builder.build(sample);
            shaped.break_all_lines(None);
            let advance = shaped.full_width();
            if whitespace {
                let spaces = if symbol == "\t" { 4 } else { 1 };
                x += (advance.round() as u32).min(w) * spaces;
                width = width.max(x);
                mask_size(width, height)?;
                continue;
            }
            let mut glyphs = Vec::new();
            for run in shaped
                .lines()
                .flat_map(|line| line.items())
                .filter_map(|item| match item {
                    PositionedLayoutItem::GlyphRun(run) => Some(run),
                    PositionedLayoutItem::InlineBox(_) => None,
                })
            {
                let font_data = run.run().font();
                let font = FontRef::from_index(font_data.data.as_ref(), font_data.index as usize)
                    .ok_or("Could not read the selected font.")?;
                let mut scaler = scale
                    .builder(font)
                    .size(run.run().font_size())
                    .normalized_coords(run.run().normalized_coords())
                    .build();
                for glyph in run.positioned_glyphs() {
                    if glyph.id == 0 {
                        return Err(format!("No installed font could draw {symbol:?}.").into());
                    }
                    if let Some(image) = Render::new(&[
                        Source::Outline,
                        Source::ColorOutline(0),
                        Source::ColorBitmap(swash::scale::StrikeWith::BestFit),
                    ])
                    .render(&mut scaler, u16::try_from(glyph.id)?)
                    .filter(|img| img.placement.width > 0 && img.placement.height > 0)
                    {
                        let x = glyph.x.round() as i32 + image.placement.left;
                        let y = (glyph.y - run.baseline()).round() as i32 - image.placement.top;
                        glyphs.push((x, y, image));
                    }
                }
            }
            if let Some(tile) = fit(glyphs, advance, w, h)? {
                let origin = (x + tile.left, row as u32 * dy + tile.top);
                x += tile.advance;
                width = width.max(x);
                mask_size(width, height)?;
                tiles.push((origin, tile.ink));
            }
        }
    }
    let mut grid = vec![0; mask_size(width, height)?];
    for ((x, y), tile) in tiles {
        for (i, samples) in tile.rows().enumerate() {
            let start = (y as usize + i) * width as usize + x as usize;
            for (dst, src) in grid[start..].iter_mut().zip(samples) {
                *dst = src[0];
            }
        }
    }
    render_mask(width, height, grid)
}

struct Tile {
    ink: GrayImage,
    left: u32,
    top: u32,
    advance: u32,
}

/// Keep a common em size and baseline for narrow glyphs and punctuation, and
/// shrink oversize ink uniformly so accents and wide glyphs stay in their box.
fn fit(glyphs: Vec<(i32, i32, Image)>, advance: f32, w: u32, h: u32) -> Result<Option<Tile>> {
    let Some(left) = glyphs.iter().map(|g| g.0).min() else {
        return Ok(None);
    };
    let top = glyphs.iter().map(|g| g.1).min().unwrap();
    let right = glyphs
        .iter()
        .map(|g| g.0 + g.2.placement.width as i32)
        .max()
        .unwrap();
    let bottom = glyphs
        .iter()
        .map(|g| g.1 + g.2.placement.height as i32)
        .max()
        .unwrap();
    let (ink_w, ink_h) = ((right - left) as u32, (bottom - top) as u32);
    mask_size(ink_w, ink_h)?;
    let mut tile = GrayImage::new(ink_w, ink_h);
    for (x, y, img) in glyphs {
        let stride = if img.content == Content::Mask { 1 } else { 4 };
        for (i, bytes) in img.data.chunks_exact(stride).enumerate() {
            let i = i as u32;
            let px = (x - left) as u32 + i % img.placement.width;
            let py = (y - top) as u32 + i / img.placement.width;
            let pixel = tile.get_pixel_mut(px, py);
            *pixel = Luma([pixel[0].max(bytes[stride - 1])]);
        }
    }
    // Keep the font's side bearings. Clamp overhangs rather than letting
    // separately fitted graphemes draw over one another.
    let lead = left.max(0) as f32;
    let trail = (advance - right as f32).max(0.0);
    let natural_width = lead + ink_w as f32 + trail;
    let scale = (w as f32 / natural_width)
        .min(h as f32 / ink_h as f32)
        .min(1.0);
    let tile = if scale < 1.0 {
        let dimension = |n: u32| ((n as f32 * scale).round() as u32).max(1);
        resize(
            &tile,
            dimension(ink_w),
            dimension(ink_h),
            FilterType::Triangle,
        )
    } else {
        tile
    };
    let left = ((lead * scale).round() as u32).min(w - tile.width());
    let top = (h as f32 * 0.8 + top as f32 * scale).round() as i32;
    let top = top.clamp(0, (h - tile.height()) as i32) as u32;
    let advance = ((natural_width * scale).round() as u32).max(left + tile.width());
    Ok(Some(Tile {
        ink: tile,
        left,
        top,
        advance,
    }))
}
