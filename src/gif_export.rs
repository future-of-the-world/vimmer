//! GIF89a export for ordered scripts and live Canvas snapshots.

#[cfg(not(target_arch = "wasm32"))]
mod vms;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use vms::from_vms;

use gif::{Encoder, EncodingError, Frame, Repeat};
use std::borrow::Cow;

pub(crate) const DEFAULT_SECONDS: u16 = 5;
const MAX_SIDE: u16 = 512;
const PALETTE_STEPS: u8 = 15;

fn shade(alpha: u8) -> u8 {
    ((u16::from(alpha) * u16::from(PALETTE_STEPS) + 127) / 255) as u8
}

fn encode(
    width: u16,
    height: u16,
    seconds: u16,
    frame_delay: u16, // GIF delays are in hundredths of a second.
    reveal_frames: u16,
    palette: &[u8],
    mut paint: impl FnMut(&mut [u8], f64),
) -> Result<Vec<u8>, EncodingError> {
    let mut gif = Encoder::new(Vec::new(), width, height, palette)?;
    gif.set_repeat(Repeat::Infinite)?;
    let mut pixels = vec![0; usize::from(width) * usize::from(height)];
    let hold = seconds * 100 - reveal_frames * frame_delay;
    for frame in 0..=reveal_frames {
        paint(&mut pixels, f64::from(frame) / f64::from(reveal_frames));
        gif.write_frame(&Frame {
            width,
            height,
            delay: if frame == reveal_frames {
                hold
            } else {
                frame_delay
            },
            buffer: Cow::Borrowed(&pixels),
            ..Frame::default()
        })?;
    }
    gif.into_inner()
}

#[cfg(any(target_arch = "wasm32", test))]
fn from_snapshot(width: u16, height: u16, rgba: &[u8]) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width.max(height) > MAX_SIDE {
        return Err("Invalid GIF dimensions".into());
    }
    let (w, h) = (usize::from(width), usize::from(height));
    if rgba.len() != w * h * 4 {
        return Err("Invalid GIF pixels".into());
    }
    let ink: Vec<_> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| shade(p[3]))
        .collect();
    // Blend Vimmer's charcoal ink onto white as in the snapshot export.
    let palette: Vec<u8> = (0..=PALETTE_STEPS)
        .flat_map(|i| [0x30, 0x35, 0x32].map(|ink| 255 - ((255 - ink) * u16::from(i) / 15) as u8))
        .collect();
    // The live canvas has geometry but no playback order. Wipe along the
    // longer axis so even a very tall or wide drawing reveals smoothly.
    let frame_delay = 10;
    encode(
        width,
        height,
        DEFAULT_SECONDS,
        frame_delay,
        DEFAULT_SECONDS * 80 / frame_delay,
        &palette,
        |frame, progress| {
            let edge = (progress * w.max(h) as f64).round() as usize;
            frame.fill(0);
            if w >= h {
                for (row, source) in frame.chunks_exact_mut(w).zip(ink.chunks_exact(w)) {
                    row[..edge].copy_from_slice(&source[..edge]);
                }
            } else {
                frame[..edge * w].copy_from_slice(&ink[..edge * w]);
            }
        },
    )
    .map_err(|error| error.to_string())
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn encode_canvas_gif(width: u16, height: u16, rgba: &[u8]) -> Result<Vec<u8>, String> {
    from_snapshot(width, height, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_wipes_along_longer_axis_then_holds() {
        for (width, height, middle) in [(2, 1, [15, 0]), (1, 2, [15, 0])] {
            let result = from_snapshot(width, height, &[0, 0, 0, 255, 0, 0, 0, 255]).unwrap();
            let mut reader = gif::Decoder::new(std::io::Cursor::new(result)).unwrap();
            assert_eq!(reader.repeat(), Repeat::Infinite);
            for i in 0..=40 {
                let frame = reader.read_next_frame().unwrap().unwrap();
                assert_eq!(frame.delay, if i == 40 { 100 } else { 10 });
                if let Some(expected) = match i {
                    0 => Some([0, 0]),
                    20 => Some(middle),
                    40 => Some([15, 15]),
                    _ => None,
                } {
                    assert_eq!(frame.buffer.as_ref(), expected);
                }
            }
            assert!(reader.read_next_frame().unwrap().is_none());
        }
    }
}
