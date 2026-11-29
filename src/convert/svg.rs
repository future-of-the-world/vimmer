use super::{Options, Result, fit_dimensions, flatten};
use image::{DynamicImage, GrayImage, RgbaImage};
use resvg::{tiny_skia, usvg};

pub(crate) const MAX_SVG_BYTES: usize = 1 << 20;
const SVG_NS: &str = "http://www.w3.org/2000/svg";

fn is_svg_name(bytes: &[u8]) -> bool {
    let end = bytes
        .iter()
        .position(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/'))
        .unwrap_or(bytes.len());
    bytes[..end].rsplit(|&byte| byte == b':').next() == Some(b"svg")
}

// Route XML with an SVG root without treating arbitrary XML, HTML, and URLs as images.
pub(crate) fn looks_like_svg(bytes: &[u8]) -> bool {
    let mut tail = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    loop {
        tail = tail.trim_ascii_start();
        let prefix = if let Some(rest) = tail.strip_prefix(b"<!--") {
            (rest, b"-->".as_slice())
        } else if let Some(rest) = tail.strip_prefix(b"<?") {
            (rest, b"?>".as_slice())
        } else if let Some(rest) = tail.strip_prefix(b"<!DOCTYPE") {
            // Route SVG doctypes to the parser so it can reject DTDs explicitly.
            return is_svg_name(rest.trim_ascii_start());
        } else {
            return tail.strip_prefix(b"<").is_some_and(is_svg_name);
        };
        let (rest, terminator) = prefix;
        let Some(end) = rest
            .windows(terminator.len())
            .position(|part| part == terminator)
        else {
            return false;
        };
        tail = &rest[end + terminator.len()..];
    }
}

fn validate_layers(group: &usvg::Group, remaining: u64) -> Result<()> {
    let remaining = remaining
        .checked_sub(u64::from(group.should_isolate()))
        .ok_or("SVG has too many nested compositing layers for this fit")?;
    for node in group.children() {
        if let usvg::Node::Group(child) = node {
            validate_layers(child, remaining)?;
        }
    }
    Ok(())
}

pub(super) fn rasterize(bytes: &[u8], fit: &Options) -> Result<GrayImage> {
    if bytes.len() > MAX_SVG_BYTES {
        return Err("SVG input exceeds 1 MiB".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "SVG input must be UTF-8")?;
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            nodes_limit: 8192,
            ..Default::default()
        },
    )
    .map_err(|error| format!("invalid SVG XML: {error}"))?;
    if !doc.root_element().has_tag_name((SVG_NS, "svg")) {
        return Err("SVG root must be in the http://www.w3.org/2000/svg namespace".into());
    }
    let mut clips = 0;
    for node in doc
        .descendants()
        .filter(|node| node.tag_name().namespace() == Some(SVG_NS))
    {
        let name = node.tag_name().name();
        // Patterns can allocate offscreen surfaces independent of the output size;
        // references can expand the tree before usvg's output node count is known.
        if matches!(name, "pattern" | "use" | "filter" | "mask") {
            return Err(format!("SVG <{name}> is not supported").into());
        }
        if name == "clipPath" {
            clips += 1;
            if clips > 32 {
                return Err("SVG contains more than 32 clip paths".into());
            }
        }
    }
    let options = usvg::Options {
        max_depth: 32,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &options)
        .map_err(|error| format!("could not render SVG: {error}"))?;
    if !tree.filters().is_empty() {
        return Err("SVG filters are not supported".into());
    }
    for clip in tree.clip_paths() {
        if clip.clip_path().is_some() {
            return Err("SVG nested clip paths are not supported".into());
        }
        validate_layers(clip.root(), 0)?;
    }
    let source = tree.size();
    let (w, h) = fit_dimensions(f64::from(source.width()), f64::from(source.height()), fit)?;
    // resvg can allocate an isolated layer up to 5x the canvas on each axis.
    // Limit simultaneous layers in proportion to the size of the fit.
    validate_layers(tree.root(), 2_000_000 / (u64::from(w) * u64::from(h)))?;
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("could not allocate SVG raster")?;
    let scale = (w as f32 / source.width()).min(h as f32 / source.height());
    if !scale.is_finite() || scale <= 0.0 {
        return Err("SVG dimensions are outside the supported range".into());
    }
    let x = (w as f32 - source.width() * scale) * 0.5;
    let y = (h as f32 - source.height() * scale) * 0.5;
    let transform = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, x, y);
    // tiny-skia stores premultiplied pixels. Render onto opaque white so the
    // RGBA buffer entering the shared luma conversion needs no unpremultiply.
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let rgba = RgbaImage::from_raw(w, h, pixmap.take()).ok_or("invalid SVG raster dimensions")?;
    Ok(flatten(DynamicImage::ImageRgba8(rgba)))
}
