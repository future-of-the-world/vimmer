//! Original, deterministic soft mallet tones; no recordings or third-party samples.

use std::f32::consts::{PI, TAU};

const SAMPLE_RATE: u32 = 44_100;
pub(crate) const DURATION: f32 = 0.18;

/// A short mono PCM16 WAV, with a rounded attack and silent endpoints.
/// Slight detuning changes texture without assigning a melody to directions.
pub fn felt_wav(variant: usize) -> Vec<u8> {
    let frequency = [240.0, 243.0, 237.0][variant % 3];
    let frames = (SAMPLE_RATE as f32 * DURATION) as u32;
    let data_size = frames * 2;
    let mut wav = Vec::with_capacity(44 + data_size as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_size).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1_u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes()); // block alignment
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());
    for frame in 0..frames {
        let t = frame as f32 / SAMPLE_RATE as f32;
        let attack = 0.5 - 0.5 * (PI * (t / 0.008).min(1.0)).cos();
        let remaining = (frames - 1 - frame) as f32 / SAMPLE_RATE as f32;
        let release = 0.5 - 0.5 * (PI * (remaining / 0.030).min(1.0)).cos();
        let body = (TAU * frequency * t).sin();
        let overtone = 0.08 * (TAU * frequency * 2.0 * t).sin();
        let sample = 0.70 * attack * release * (-t / 0.045).exp() * (body + overtone);
        wav.extend_from_slice(&((sample * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::audio::{AudioSource, Decodable};

    #[test]
    fn generated_wavs_decode_to_finite_bounded_pcm() {
        for variant in 0..3 {
            let bytes = felt_wav(variant);
            assert_eq!(&bytes[..4], b"RIFF");
            let expected = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize + 8;
            assert_eq!(bytes.len(), expected);
            let source = AudioSource {
                bytes: bytes.into(),
            };
            let samples: Vec<_> = source.decoder().collect();
            assert_eq!(samples.len(), (SAMPLE_RATE as f32 * DURATION) as usize);
            assert_eq!(samples.first(), Some(&0.0));
            assert_eq!(samples.last(), Some(&0.0));
            assert!(samples.iter().all(|x| x.is_finite() && x.abs() < 0.75));
            assert!(samples.iter().any(|x| x.abs() > 0.1));
        }
    }

    #[test]
    fn variants_are_distinct_and_reproducible() {
        assert_eq!(felt_wav(0), felt_wav(3));
        assert_ne!(felt_wav(0), felt_wav(1));
        assert_ne!(felt_wav(1), felt_wav(2));
    }
}
