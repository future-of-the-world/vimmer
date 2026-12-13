mod webp;
use super::{Command, Op, Result};
use crate::motion::vma;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};
use std::{io::Cursor, path::Path};

const SIZE: u32 = 512;
const CONVERT: Command = Command::Data(Op::Convert);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Image,
    Text,
    Vms,
    Vma,
}

impl Input {
    pub fn parse(name: &str) -> Result<Self> {
        match name.to_ascii_lowercase().as_str() {
            "vms" => Ok(Self::Vms),
            "vma" => Ok(Self::Vma),
            "image" => Ok(Self::Image),
            _ => Err(CONVERT.usage_error("--from expects vms, vma or image")),
        }
    }

    pub fn resolve(src: Option<&Path>, from: Option<Self>, text: bool) -> Result<Self> {
        if text {
            if from.is_some() {
                return Err(CONVERT.usage_error("choose --text or --from, not both"));
            }
            return Ok(Self::Text);
        }
        let ext = src.and_then(Path::extension).and_then(|e| e.to_str());
        Ok(from
            .or_else(|| ext.and_then(|e| Self::parse(e).ok()))
            .unwrap_or(Self::Image))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Output {
    Vms,
    Vma,
    Svg,
    Png,
    Webp,
}

impl Output {
    pub fn parse(name: &str) -> Result<Self> {
        match name.to_ascii_lowercase().as_str() {
            "vms" => Ok(Self::Vms),
            "vma" => Ok(Self::Vma),
            "svg" => Ok(Self::Svg),
            "png" => Ok(Self::Png),
            "webp" => Ok(Self::Webp),
            _ => Err(CONVERT.usage_error("expected output format vms, vma, svg, png or webp")),
        }
    }

    pub fn resolve(dst: Option<&Path>, to: Option<Self>, input: Input) -> Result<Self> {
        let target = if let Some(path) = dst {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            let format = Self::parse(ext)?;
            if to.is_some_and(|t| t != format) {
                return Err(CONVERT.usage_error("--to conflicts with output extension"));
            }
            format
        } else {
            to.unwrap_or(if input == Input::Vms {
                Self::Vma
            } else {
                Self::Vms
            })
        };
        match (input, target) {
            (Input::Vms, Self::Vms) | (Input::Vma, Self::Vma) => {
                Err(CONVERT.usage_error("input and output formats must differ"))
            }
            (Input::Image | Input::Text, Self::Svg | Self::Png | Self::Webp) => {
                Err(CONVERT.usage_error("image export requires VMS or VMA input"))
            }
            _ => Ok(target),
        }
    }

    pub fn binary(self) -> bool {
        matches!(self, Self::Vma | Self::Png | Self::Webp)
    }

    pub fn restore(self, image: &[u8]) -> Result<Option<Vec<u8>>> {
        let Some(bytes) = webp::extract(image)? else {
            return Ok(None);
        };
        match self {
            Self::Vma => Ok(Some(bytes.to_vec())),
            Self::Vms => Ok(Some(vma::decompile(bytes)?.into_bytes())),
            _ => unreachable!("image imports produce VMS or VMA"),
        }
    }

    pub fn export(self, bytes: &[u8]) -> Result<Vec<u8>> {
        if self == Self::Vms {
            return Ok(vma::decompile(bytes)?.into_bytes());
        }
        let svg = drawing_svg(bytes)?;
        match self {
            Self::Svg => Ok(svg.into_bytes()),
            Self::Png => encode(&svg, ImageFormat::Png),
            Self::Webp => webp::embed(encode(&svg, ImageFormat::WebP)?, bytes),
            _ => unreachable!("only image exports need SVG"),
        }
    }
}

fn drawing_svg(bytes: &[u8]) -> Result<String> {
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

fn raster(svg: &str) -> Result<RgbaImage> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = SIZE as f32 / w.max(h);
    let center = |extent| (SIZE as f32 - extent * scale) / 2.0;
    let transform = tiny_skia::Transform::from_row(scale, 0., 0., scale, center(w), center(h));
    let mut pixmap = tiny_skia::Pixmap::new(SIZE, SIZE).ok_or("could not allocate raster")?;
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let rgba = RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let c = pixmap.pixel(x, y).unwrap().demultiply();
        Rgba([c.red(), c.green(), c.blue(), c.alpha()])
    });
    Ok(rgba)
}

fn encode(svg: &str, format: ImageFormat) -> Result<Vec<u8>> {
    let rgba = raster(svg)?;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba).write_to(&mut out, format)?;
    Ok(out.into_inner())
}
