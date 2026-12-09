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
    let (dx, dy) = (w + w.div_ceil(8), h + h.div_ceil(6));
    let lines: Vec<Vec<&str>> = source
        .split('\n')
        .map(|line| {
            line.graphemes(true)
                .flat_map(|symbol| {
                    // Tabs have the same fixed advance as four spaces.
                    if symbol == "\t" {
                        [Some(" "); 4]
                    } else {
                        [Some(symbol), None, None, None]
                    }
                })
                .flatten()
                .collect()
        })
        .collect();
    let cols = lines.iter().map(Vec::len).max().unwrap_or(0) as u32;
    if cols == 0 {
        return Err("The text has no drawable ink.".into());
    }
    let width = (cols - 1) * dx + w;
    let height = (lines.len() as u32 - 1) * dy + h;
    let mut grid = vec![0; mask_size(width, height)?];
    let mut fonts = FontContext::new();
    fonts.collection.register_fonts(
        parley::fontique::Blob::new(std::sync::Arc::new(
            include_bytes!("../../../assets/fonts/FiraMono-Regular.ttf").as_slice(),
        )),
        None,
    );
    let mut layout = LayoutContext::new();
    let mut scale = ScaleContext::new();

    for (row, line) in lines.into_iter().enumerate() {
        for (col, symbol) in line.into_iter().enumerate() {
            if symbol.chars().all(char::is_whitespace) {
                continue;
            }
            if symbol.len() > 128 || symbol.chars().any(char::is_control) {
                return Err(format!("Cannot draw text symbol {symbol:?}.").into());
            }
            let mut builder = layout.ranged_builder(&mut fonts, symbol, 1.0, true);
            builder.push_default(StyleProperty::FontSize(h as f32));
            builder.push_default(StyleProperty::FontFamily("sans-serif, Fira Mono".into()));
            let mut shaped: Layout<()> = builder.build(symbol);
            shaped.break_all_lines(None);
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
            if let Some((tile, y)) = fit(glyphs, w, h)? {
                let x = col as u32 * dx + (w - tile.width()) / 2;
                let y = row as u32 * dy + y;
                for (i, samples) in tile.rows().enumerate() {
                    let start = (y as usize + i) * width as usize + x as usize;
                    for (dst, src) in grid[start..].iter_mut().zip(samples) {
                        *dst = src[0];
                    }
                }
            }
        }
    }
    render_mask(width, height, grid)
}

/// Keep a common em size and baseline for narrow glyphs and punctuation, and
/// shrink oversize ink uniformly so accents and wide glyphs stay in their box.
fn fit(glyphs: Vec<(i32, i32, Image)>, w: u32, h: u32) -> Result<Option<(GrayImage, u32)>> {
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
    let scale = (w as f32 / ink_w as f32)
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
    let y = (h as f32 * 0.8 + top as f32 * scale).round() as i32;
    let y = y.clamp(0, (h - tile.height()) as i32) as u32;
    Ok(Some((tile, y)))
}
