use super::{Command, Op, Result};
use crate::{drawing_image, motion::vma};
use std::path::Path;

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
        let Some(bytes) = drawing_image::extract(image)? else {
            return Ok(None);
        };
        match self {
            Self::Vma => Ok(Some(bytes.to_vec())),
            Self::Vms => Ok(Some(vma::decompile(bytes)?.into_bytes())),
            _ => unreachable!("image imports produce VMS or VMA"),
        }
    }

    pub fn export(self, bytes: &[u8]) -> Result<Vec<u8>> {
        match self {
            Self::Vms => Ok(vma::decompile(bytes)?.into_bytes()),
            Self::Svg => Ok(drawing_image::drawing_svg(bytes)?.into_bytes()),
            Self::Png => {
                drawing_image::encode(&drawing_image::drawing_svg(bytes)?, image::ImageFormat::Png)
            }
            Self::Webp => drawing_image::webp(bytes),
            Self::Vma => unreachable!("VMA input cannot target VMA"),
        }
    }
}
