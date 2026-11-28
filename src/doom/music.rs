//! Stream the IWAD's MIDI score with a small, device-independent wavetable synth.
use bevy::{
    audio::{ChannelCount, Decodable, SampleRate, Source},
    prelude::*,
};
use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use std::{f32::consts::TAU, sync::Arc, time::Duration};

const RATE: u32 = 22_050;
const POLYPHONY: usize = 48;

#[derive(Asset, TypePath)]
pub(super) struct Track(Arc<Score>);

struct Score {
    events: Vec<(u64, usize, MidiMessage)>,
    frames: u64,
}

impl Track {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let midi = Smf::parse(bytes).ok()?;
        let Timing::Metrical(ppq) = midi.header.timing else {
            return None;
        };
        let divisor = u128::from(ppq.as_int()) * 1_000_000;
        if divisor == 0 || midi.header.format == midly::Format::Sequential {
            return None;
        }
        let mut merged = Vec::new();
        for track in midi.tracks {
            let mut tick = 0_u64;
            for event in track {
                tick += u64::from(event.delta.as_int());
                merged.push((tick, event.kind));
            }
        }
        // Stable sort preserves in-track ordering of events at the same tick.
        merged.sort_by_key(|event| event.0);
        let (mut time, mut last_tick, mut tempo) = (0_u128, 0_u64, 500_000_u128);
        let mut events = Vec::new();
        for (tick, event) in merged {
            time += u128::from(tick - last_tick) * tempo * u128::from(RATE);
            last_tick = tick;
            match event {
                TrackEventKind::Meta(MetaMessage::Tempo(value)) => {
                    tempo = u128::from(value.as_int()).max(1);
                }
                TrackEventKind::Midi { channel, message } => {
                    events.push((
                        (time / divisor) as u64,
                        usize::from(channel.as_int()),
                        message,
                    ));
                }
                _ => (),
            }
        }
        let frames = (time / divisor) as u64;
        (!events.is_empty() && frames > 0).then(|| Self(Arc::new(Score { events, frames })))
    }
}

#[derive(Clone, Copy)]
struct Channel {
    program: u8,
    volume: f32,
    expression: f32,
    bend: f32,
    sustain: bool,
}

impl Channel {
    const DEFAULT: Self = Self {
        program: 0,
        volume: 100.0 / 127.0,
        expression: 1.0,
        bend: 1.0,
        sustain: false,
    };
}

struct Voice {
    channel: usize,
    key: u8,
    phase: u32,
    step: f32,
    table: usize,
    level: f32,
    decay: f32,
    age: u32,
    released: bool,
}

pub(super) struct Synth {
    score: Arc<Score>,
    channels: [Channel; 16],
    voices: Vec<Voice>,
    tables: [[f32; 256]; 5],
    frame: u64,
    next: usize,
    rng: u32,
}

impl Decodable for Track {
    type Decoder = Synth;

    fn decoder(&self) -> Synth {
        // A few band-limited families, rather than a large GM sample bank.
        const HARMONICS: [[f32; 5]; 5] = [
            [0.70, 0.19, 0.09, 0.00, 0.02], // keys and mallets
            [0.53, 0.23, 0.13, 0.07, 0.04], // strings, guitars and brass
            [0.83, 0.00, 0.13, 0.00, 0.04], // winds and square leads
            [0.94, 0.05, 0.01, 0.00, 0.00], // bass
            [1.00, 0.00, 0.00, 0.00, 0.00], // sine, including kick drums
        ];
        Synth {
            score: self.0.clone(),
            channels: [Channel::DEFAULT; 16],
            voices: Vec::with_capacity(POLYPHONY),
            tables: HARMONICS.map(|harmonics| {
                std::array::from_fn(|i| {
                    let angle = TAU * i as f32 / 256.0;
                    harmonics
                        .iter()
                        .enumerate()
                        .map(|(i, weight)| weight * (angle * (i + 1) as f32).sin())
                        .sum()
                })
            }),
            frame: 0,
            next: 0,
            rng: 1,
        }
    }
}

impl Synth {
    fn event(&mut self, ch: usize, event: MidiMessage) {
        let channel = &mut self.channels[ch];
        let amplitude = |v: midly::num::u7| f32::from(v.as_int()) / 127.0;
        match event {
            MidiMessage::NoteOn { key, vel } if vel.as_int() != 0 => {
                let key = key.as_int();
                let frequency = 440.0 * 2.0_f32.powf((f32::from(key) - 69.0) / 12.0);
                let (table, frequency, decay) = if ch == 9 {
                    match key {
                        35 | 36 => (4, 65.0, 0.9987),  // kick
                        38 | 40 => (4, 170.0, 0.9986), // snare (tone + noise)
                        42 | 44 => (4, 820.0, 0.9940), // closed hat
                        _ => (4, frequency, 0.9991),
                    }
                } else {
                    match channel.program / 8 {
                        0 | 1 | 14 => (0, frequency, 0.99987),
                        4 => (3, frequency, 0.99996),
                        8..=10 => (2, frequency, 0.99999),
                        _ => (1, frequency, 0.99996),
                    }
                };
                if self.voices.len() == POLYPHONY {
                    let (quiet, _) = self
                        .voices
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| a.level.total_cmp(&b.level))
                        .unwrap();
                    self.voices.swap_remove(quiet);
                }
                self.voices.push(Voice {
                    channel: ch,
                    key,
                    phase: 0,
                    step: frequency * (4_294_967_296.0 / RATE as f32),
                    table: if frequency > 2_000.0 { 4 } else { table },
                    level: amplitude(vel).powi(2),
                    decay,
                    age: 0,
                    released: false,
                });
            }
            MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                if ch != 9
                    && let Some(voice) = self
                        .voices
                        .iter_mut()
                        .find(|v| v.channel == ch && v.key == key.as_int() && !v.released)
                {
                    voice.released = true;
                }
            }
            MidiMessage::ProgramChange { program } => channel.program = program.as_int(),
            MidiMessage::PitchBend { bend } => channel.bend = 2.0_f32.powf(bend.as_f32() / 6.0),
            MidiMessage::Controller { controller, value } => match controller.as_int() {
                7 => channel.volume = amplitude(value),
                11 => channel.expression = amplitude(value),
                64 => channel.sustain = value.as_int() >= 64,
                120 => self.voices.retain(|v| v.channel != ch),
                121 => {
                    let program = channel.program;
                    *channel = Channel {
                        program,
                        ..Channel::DEFAULT
                    };
                }
                123 => {
                    for voice in self.voices.iter_mut().filter(|v| v.channel == ch) {
                        voice.released = true;
                    }
                }
                _ => (),
            },
            _ => (),
        }
    }
}

impl Iterator for Synth {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.frame == self.score.frames {
            self.frame = 0;
            self.next = 0;
            self.rng = 1;
            self.voices.clear();
            self.channels = [Channel::DEFAULT; 16];
        }
        while let Some(&(frame, ch, event)) = self.score.events.get(self.next) {
            if frame > self.frame {
                break;
            }
            self.event(ch, event);
            self.next += 1;
        }
        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (self.rng >> 16) as f32 * (2.0 / 65_535.0) - 1.0;
        let mut mix = 0.0;
        self.voices.retain_mut(|v| {
            let channel = self.channels[v.channel];
            let mut wave = self.tables[v.table][(v.phase >> 24) as usize];
            let mut bend = channel.bend;
            if v.channel == 9 {
                wave = match v.key {
                    35 | 36 => {
                        bend *= 1.0 + v.level;
                        wave
                    }
                    38 | 40 => 0.25 * wave + 0.75 * noise,
                    _ => 0.12 * wave + 0.60 * noise,
                };
            }
            v.phase = v.phase.wrapping_add((v.step * bend) as u32);
            let attack = v.age.min(RATE / 200) as f32 / (RATE / 200) as f32;
            v.age += 1;
            mix += wave * attack * v.level * channel.volume * channel.expression;
            v.level *= if v.released && !channel.sustain {
                0.998
            } else {
                v.decay
            };
            v.level > 0.0005
        });
        self.frame += 1;
        // Soft-limit dense arrangements and fade the last 10 ms before looping.
        let tail = (self.score.frames - self.frame).min(u64::from(RATE / 100));
        let gain = 0.22 * tail as f32 / (RATE / 100) as f32;
        Some(gain * mix / (1.0 + 0.25 * mix.abs()))
    }
}

impl Source for Synth {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(1).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_changes_place_notes_and_loop_at_exact_sample_boundaries() {
        // 96 ticks/quarter. Start a note at tick 0, change tempo at tick 96,
        // then release at tick 192 (0.5 + 0.25 seconds in all).
        let data = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x13\0\x90\x3c\x7f\x60\xff\x51\x03\x03\xd0\x90\x60\x80\x3c\0\0\xff\x2f\0";
        let track = Track::parse(data).unwrap();
        assert_eq!(track.0.frames, u64::from(RATE) * 3 / 4);
        let mut playback = track.decoder();
        let first: Vec<_> = playback.by_ref().take(420).collect();
        assert!(first.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        assert!(first.iter().any(|s| s.abs() > 0.02));
        assert_eq!(playback.nth(track.0.frames as usize - 421), Some(0.0));
        assert!(playback.take(420).eq(first));
    }
}
