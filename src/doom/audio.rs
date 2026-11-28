//! Project simulation events onto the bundled Freedoom effects, without touching game state.
use super::{Session, music::Track};
use crate::Preferences;
use bevy::{
    audio::{AddAudioSource, AudioPlugin, AudioSink, AudioSinkPlayback, AudioSource, Volume},
    prelude::*,
};
use neurodoom::{
    AmmoType, EntityId,
    game_data::ActionId,
    specials::{DoorDirection, SpecialThinker},
    world::{PlayerState, World},
};
use std::collections::{HashMap, hash_map::Entry};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Effect {
    Pistol,
    Shotgun,
    Rocket,
    Plasma,
    Bfg,
    Punch,
    Saw,
    Pickup,
    Weapon,
    Hurt,
    Death,
    Open,
    Close,
}

impl Effect {
    fn lump(self) -> &'static str {
        match self {
            Self::Pistol => "DSPISTOL",
            Self::Shotgun => "DSSHOTGN",
            Self::Rocket => "DSRLAUNC",
            Self::Plasma => "DSPLASMA",
            Self::Bfg => "DSBFG",
            Self::Punch => "DSPUNCH",
            Self::Saw => "DSSAWFUL",
            Self::Pickup => "DSITEMUP",
            Self::Weapon => "DSWPNUP",
            Self::Hurt => "DSPLPAIN",
            Self::Death => "DSPLDETH",
            Self::Open => "DSDOROPN",
            Self::Close => "DSDORCLS",
        }
    }
}

#[derive(Default)]
pub(super) struct Cues {
    pub effects: Vec<Effect>,
    doors: HashMap<u16, DoorDirection>,
    next_doors: HashMap<u16, DoorDirection>,
}

impl Cues {
    pub fn observe(&mut self, world: &World, player: EntityId, health: i32, before: &PlayerState) {
        let Some(body) = world.get(player) else {
            return;
        };
        let Some(now) = world.player_state(player) else {
            return;
        };
        if now.psp_state != before.psp_state || now.psp_tics > before.psp_tics {
            // Real weapon state transitions, not raw fire presses (which may
            // arrive during cooldown or at an empty weapon).
            use ActionId as A;
            let used = |kind: AmmoType| before.ammo[kind as usize] > 0;
            let effect = match now.psp_state.get().map(|state| state.action) {
                Some(A::A_FIRE_PISTOL | A::A_FIRE_CGUN) if used(AmmoType::Bullets) => {
                    Some(Effect::Pistol)
                }
                Some(A::A_FIRE_SHOTGUN) if used(AmmoType::Shells) => Some(Effect::Shotgun),
                Some(A::A_FIRE_MISSILE) if used(AmmoType::Rockets) => Some(Effect::Rocket),
                Some(A::A_FIRE_PLASMA) if used(AmmoType::Cells) => Some(Effect::Plasma),
                Some(A::A_BFG_SOUND) => Some(Effect::Bfg),
                Some(A::A_PUNCH) => Some(Effect::Punch),
                Some(A::A_SAW) => Some(Effect::Saw),
                _ => None,
            };
            self.effects.extend(effect);
        }
        if health > 0 && body.health <= 0 {
            self.effects.push(Effect::Death);
        } else if body.health > 0 && body.health < health {
            self.effects.push(Effect::Hurt);
        }
        if now.weapon_owned != before.weapon_owned {
            self.effects.push(Effect::Weapon);
        } else if body.health > health
            || now.armor_points > before.armor_points
            || now.cards != before.cards
            || now.ammo.iter().zip(before.ammo).any(|(&a, b)| a > b)
        {
            self.effects.push(Effect::Pickup);
        }
        // Each opening/closing transition is audible once, not once per tic.
        // Coalesce simultaneous doors to one cue in each direction.
        let (mut opens, mut closes) = (false, false);
        self.next_doors.clear();
        for special in &world.specials {
            if let SpecialThinker::Door(door) = special {
                self.next_doors.insert(door.sector, door.direction);
                if self.doors.get(&door.sector) != Some(&door.direction) {
                    opens |= door.direction == DoorDirection::Opening;
                    closes |= door.direction == DoorDirection::Closing;
                }
            }
        }
        std::mem::swap(&mut self.doors, &mut self.next_doors);
        self.effects.extend(opens.then_some(Effect::Open));
        self.effects.extend(closes.then_some(Effect::Close));
    }
}

fn decode_dmx(data: &[u8]) -> Option<(AudioSource, f32)> {
    if u16::from_le_bytes(data.get(..2)?.try_into().ok()?) != 3 {
        return None;
    }
    let rate = u32::from(u16::from_le_bytes(data.get(2..4)?.try_into().ok()?));
    let samples = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
    let pcm = data.get(8..)?.get(..samples as usize)?;
    if rate == 0 || samples == 0 {
        return None;
    }
    let size = samples.checked_mul(2)?;
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend(b"RIFF");
    wav.extend((size.checked_add(36)?).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes()); // PCM
    wav.extend(1_u16.to_le_bytes()); // mono
    wav.extend(rate.to_le_bytes());
    wav.extend((2 * rate).to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    let ramp = (rate as usize / 500).max(1);
    for (i, &sample) in pcm.iter().enumerate() {
        let edge = i.min(pcm.len() - 1 - i).min(ramp);
        let sample = (i32::from(sample) - 128) * 256 * edge as i32 / ramp as i32;
        wav.extend((sample as i16).to_le_bytes());
    }
    Some((
        AudioSource { bytes: wav.into() },
        samples as f32 / rate as f32,
    ))
}

#[derive(Default, Resource)]
struct Bank(HashMap<Effect, (Handle<AudioSource>, f32)>);

#[derive(Component)]
pub(super) struct Music(u64);

#[derive(Component)]
pub(super) struct Voice {
    map_epoch: u64,
    remaining: f32,
}

pub(super) fn install(app: &mut App) {
    if app.is_plugin_added::<AudioPlugin>() {
        app.add_audio_source::<Track>();
    }
    app.init_resource::<Bank>().add_systems(
        Update,
        sync.after(super::update).before(crate::CanvasSystems::Play),
    );
}

type Sources<'w> = (
    Option<ResMut<'w, Assets<AudioSource>>>,
    Option<ResMut<'w, Assets<Track>>>,
    ResMut<'w, Bank>,
);

fn sync(
    mut commands: Commands,
    time: Res<Time<Real>>,
    prefs: Res<Preferences>,
    session: Option<ResMut<Session>>,
    (clips, tracks, mut bank): Sources,
    mut voices: Query<(Entity, &mut Voice)>,
    mut music: Query<(Entity, &Music, &mut PlaybackSettings, Option<&AudioSink>)>,
) {
    let epoch = session.as_ref().map(|s| s.play.map_epoch);
    let quiet = prefs.muted || session.as_ref().is_none_or(|s| s.paused || s.play.finished);
    let mut has_music = false;
    for (entity, track, mut settings, sink) in &mut music {
        if epoch != Some(track.0) {
            commands.entity(entity).despawn();
        } else {
            has_music = true;
            // A sink may not exist yet (no device / browser gesture). Apply
            // pause to pending playback as well as to an already installed sink.
            if settings.paused != quiet {
                settings.paused = quiet;
            }
            if let Some(sink) = sink
                && sink.is_paused() != quiet
            {
                if quiet {
                    sink.pause();
                } else {
                    sink.play();
                }
            }
        }
    }
    let mut active = 0;
    for (entity, mut voice) in &mut voices {
        voice.remaining -= time.delta_secs();
        if quiet || epoch != Some(voice.map_epoch) || voice.remaining <= 0.0 {
            commands.entity(entity).despawn();
        } else {
            active += 1;
        }
    }
    let Some(mut session) = session else {
        // Release decoded effects with the session, even before asset GC.
        if let Some(mut clips) = clips {
            for (handle, _) in bank.0.values() {
                clips.remove(handle.id());
            }
        }
        bank.0.clear();
        return;
    };
    let play = &mut session.play;
    if quiet {
        play.cues.effects.clear();
        return;
    }
    if !has_music
        && let Some(mut tracks) = tracks
        && let Some(track) = play
            .lump(&format!("D_{}", play.map_name))
            .and_then(Track::parse)
    {
        commands.spawn((
            AudioPlayer(tracks.add(track)),
            // The synth loops itself without buffering a whole song.
            PlaybackSettings::ONCE.with_volume(Volume::Linear(0.32)),
            Music(play.map_epoch),
        ));
    }
    if let Some(mut clips) = clips {
        for &effect in play
            .cues
            .effects
            .iter()
            .take(10_usize.saturating_sub(active))
        {
            let (clip, duration) = match bank.0.entry(effect) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let Some((source, duration)) = play.lump(effect.lump()).and_then(decode_dmx)
                    else {
                        continue;
                    };
                    entry.insert((clips.add(source), duration))
                }
            };
            commands.spawn((
                AudioPlayer::new(clip.clone()),
                PlaybackSettings::DESPAWN.with_volume(Volume::Linear(0.17)),
                Voice {
                    map_epoch: play.map_epoch,
                    remaining: *duration + 0.25,
                },
            ));
        }
    }
    play.cues.effects.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::audio::{Decodable, Source};

    #[test]
    fn all_selected_freedoom_effects_decode_to_bounded_pcm() {
        let play = super::super::Play::new().unwrap();
        for effect in [
            Effect::Pistol,
            Effect::Shotgun,
            Effect::Rocket,
            Effect::Plasma,
            Effect::Bfg,
            Effect::Punch,
            Effect::Saw,
            Effect::Pickup,
            Effect::Weapon,
            Effect::Hurt,
            Effect::Death,
            Effect::Open,
            Effect::Close,
        ] {
            let (source, seconds) = decode_dmx(play.lump(effect.lump()).unwrap()).unwrap();
            let decoder = source.decoder();
            let rate = decoder.sample_rate().get();
            let samples: Vec<_> = decoder.collect();
            assert!((samples.len() as f32 / rate as f32 - seconds).abs() < 0.00001);
            assert!(samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
            assert!(samples.iter().any(|s| s.abs() > 0.05));
            assert_eq!(samples.first(), Some(&0.0));
            assert_eq!(samples.last(), Some(&0.0));
        }
        assert!(decode_dmx(&[0; 8]).is_none());
    }
}
