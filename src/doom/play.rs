//! One in-memory run. The engine never sees the filesystem, a window, or Vimmer's world.
use super::audio::Cues;
use neurodoom::{
    Buttons, ClassicEngine, DoomError, EntityId, HasPose, LevelExit, PeerId, PlayerAction, Pose,
    math::FRACUNIT, wad::Wad,
};

// Unmodified freedoom1.wad from https://github.com/freedoom/freedoom/releases/tag/v0.13.0, zlib level 9.
// Uncompressed SHA-256: 7323bcc168c5a45ff10749b339960e98314740a734c30d4b9f3337001f9e703d.
#[cfg(not(target_arch = "wasm32"))]
const IWAD: &[u8] = include_bytes!("data/freedoom1.wad.zlib");

pub(super) const WAD_BYTES: usize = 28_795_076;

#[cfg(not(target_arch = "wasm32"))]
fn inflate(iwad: &[u8]) -> Result<Vec<u8>, &'static str> {
    // This is one fixed IWAD. Avoid growing/copying a large output Vec and
    // oversizing the Wasm heap while both allocations are live.
    let mut wad = vec![0; WAD_BYTES];
    let bytes = miniz_oxide::inflate::decompress_slice_iter_to_slice(
        &mut wad,
        std::iter::once(iwad),
        true,
        false,
    )
    .map_err(|_| "invalid Freedoom IWAD")?;
    if bytes != wad.len() {
        return Err("unexpected Freedoom IWAD size");
    }
    Ok(wad)
}
const PLAYER: PeerId = PeerId(0);
const TICS_PER_SECOND: f64 = 35.0;
const FRAMES_PER_SECOND: f64 = 60.0;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Map(u8, u8);

impl Map {
    const FIRST: Self = Self(1, 1);

    fn name(self) -> String {
        format!("E{}M{}", self.0, self.1)
    }

    fn next(self, exit: LevelExit) -> Option<Self> {
        Some(match (self, exit) {
            (Self(4, 8), _) => return None,
            (Self(ep, 8), _) => Self(ep + 1, 1),
            (Self(ep, 9), _) => Self(ep, [4, 6, 7, 3][usize::from(ep - 1)]),
            (Self(ep, _), LevelExit::Secret) => Self(ep, 9),
            (Self(ep, m), _) => Self(ep, m + 1),
        })
    }
}

pub(super) struct Play {
    engine: ClassicEngine,
    wad: Vec<u8>,
    map: Map,
    pub map_name: String,
    pub map_epoch: u64,
    pub finished: bool,
    pub cues: Cues,
    player: EntityId,
    previous: Pose,
    tics: f64,
    frames: f64,
    buttons: Buttons,
    weapon: u8,
}

impl Play {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new() -> Result<Self, Box<dyn std::error::Error>> {
        Self::from_wad(inflate(IWAD)?)
    }

    pub fn from_wad(wad: Vec<u8>) -> Result<Self, Box<dyn std::error::Error>> {
        let map_name = Map::FIRST.name();
        let mut engine = ClassicEngine::new(&wad, &map_name)?;
        let player = engine
            .world()
            .controlled_by(PLAYER)
            .ok_or(DoomError::NoPlayerStart)?;
        let previous = engine
            .world()
            .get(player)
            .ok_or(DoomError::NoPlayerStart)?
            .pose();
        engine.render_for(PLAYER);
        Ok(Self {
            engine,
            wad,
            map: Map::FIRST,
            map_name,
            map_epoch: 0,
            finished: false,
            cues: Cues::default(),
            player,
            previous,
            tics: 0.0,
            frames: 0.0,
            buttons: Buttons::empty(),
            weapon: 0,
        })
    }

    pub fn pixels(&self) -> &[u8] {
        self.engine.framebuffer()
    }

    pub fn lump(&self, name: &str) -> Option<&[u8]> {
        Wad::parse(&self.wad).ok()?.lump_by_name(name)
    }

    fn pose(&self) -> Pose {
        self.engine
            .world()
            .get(self.player)
            .expect("controlled player")
            .pose()
    }

    fn set_pose(&mut self, pose: Pose) {
        let player = self
            .engine
            .world_mut()
            .get_mut(self.player)
            .expect("controlled player");
        (player.x, player.y, player.z, player.angle) = (pose.x, pose.y, pose.z, pose.angle);
    }

    pub fn dead(&self) -> bool {
        self.engine
            .world()
            .get(self.player)
            .is_none_or(|e| e.health <= 0)
    }

    pub fn reset_clock(&mut self) {
        self.previous = self.pose();
        self.tics = 0.0;
        self.frames = 0.0;
        self.buttons = Buttons::empty();
        self.weapon = 0;
    }

    fn load(&mut self, map: Map, carry: bool) -> Result<(), DoomError> {
        let world = self.engine.world();
        let gear = world.player_state(self.player).filter(|_| carry).cloned();
        let health = world.get(self.player).map_or(100, |p| p.health);
        let name = map.name();
        self.engine.load_map(&self.wad, &name)?;
        self.engine.spawn_map_things(PLAYER);
        let world = self.engine.world_mut();
        self.player = world
            .controlled_by(PLAYER)
            .ok_or(DoomError::NoPlayerStart)?;
        if let Some(gear) = gear {
            world
                .get_mut(self.player)
                .ok_or(DoomError::NoPlayerStart)?
                .health = health;
            let ps = world
                .player_state_mut(self.player)
                .ok_or(DoomError::NoPlayerStart)?;
            ps.ammo = gear.ammo;
            ps.max_ammo = gear.max_ammo;
            ps.armor_type = gear.armor_type;
            ps.armor_points = gear.armor_points;
            ps.weapon_owned = gear.weapon_owned;
        }
        self.map = map;
        self.map_name = name;
        self.map_epoch += 1;
        self.finished = false;
        self.cues = Cues::default();
        self.reset_clock();
        self.engine.render_for(PLAYER);
        Ok(())
    }

    pub fn restart(&mut self) -> Result<(), DoomError> {
        self.load(if self.finished { Map::FIRST } else { self.map }, false)
    }

    /// Simulate at Doom speed regardless of monitor refresh. Present at most one frame per
    /// update, interpolating only the camera; never feed the drawn pose back into simulation.
    pub fn advance(&mut self, seconds: f64, action: PlayerAction) -> Result<bool, DoomError> {
        self.cues.effects.clear();
        if !(0.0..=0.25).contains(&seconds) {
            self.reset_clock();
            return Ok(false);
        }
        self.frames += seconds * FRAMES_PER_SECOND;
        self.tics += seconds * TICS_PER_SECOND;
        // A short click, use, or weapon key between two tics must still reach Doom once.
        self.buttons |= action.buttons;
        if action.weapon_select != 0 {
            self.weapon = action.weapon_select;
        }
        while self.tics >= 1.0 {
            self.tics -= 1.0;
            self.previous = self.pose();
            let weapon = std::mem::take(&mut self.weapon);
            let input = PlayerAction {
                buttons: std::mem::take(&mut self.buttons) | action.buttons,
                weapon_select: if weapon == 0 {
                    action.weapon_select
                } else {
                    weapon
                },
                ..action
            };
            let world = self.engine.world();
            let health = world.get(self.player).map_or(0, |player| player.health);
            let before = world.player_state(self.player).cloned();
            self.engine.simulate(&[(PLAYER, input)], &[]);
            if let Some(before) = before {
                self.cues
                    .observe(self.engine.world(), self.player, health, &before);
            }
            if self.engine.level_complete() {
                if let Some(next) = self.map.next(self.engine.level_exit()) {
                    self.load(next, self.map.0 == next.0)?;
                } else {
                    self.finished = true;
                }
                return Ok(true);
            }
        }
        // Allow 1 ms of presentation jitter (e.g. alternating 16.6/16.7 ms browser
        // frames). Debit the full interval even if early, so fast displays stay capped.
        let due = (self.frames + 0.001 * FRAMES_PER_SECOND).floor();
        if due == 0.0 {
            return Ok(false);
        }
        self.frames -= due;
        let current = self.pose();
        self.set_pose(interpolate(self.previous, current, self.tics));
        self.engine.render_for(PLAYER);
        self.set_pose(current);
        Ok(true)
    }
}

fn interpolate(a: Pose, b: Pose, t: f64) -> Pose {
    // Don't sweep through walls on a teleport. Angles wrap in one unsigned turn.
    if a.x.abs_diff(b.x).max(a.y.abs_diff(b.y)) > (64 * FRACUNIT) as u32 {
        return b;
    }
    let lerp = |a, b| (f64::from(a) + (f64::from(b) - f64::from(a)) * t) as i32;
    let turn = b.angle.wrapping_sub(a.angle) as i32;
    Pose {
        x: lerp(a.x, b.x),
        y: lerp(a.y, b.y),
        z: lerp(a.z, b.z),
        angle: a.angle.wrapping_add_signed((f64::from(turn) * t) as i32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_rate_does_not_change_doom_time_or_feed_interpolation_back_into_play() {
        let action = PlayerAction {
            forward_move: 25,
            angle_turn: 512,
            ..Default::default()
        };
        let run = |hz| {
            let mut play = Play::new().unwrap();
            let initial = play.pixels().to_vec();
            let mut frames = 0;
            let mut distinct = 0;
            let mut last = initial.clone();
            for _ in 0..hz {
                if play.advance(1.0 / f64::from(hz), action).unwrap() {
                    frames += 1;
                    distinct += u32::from(last != play.pixels());
                    last.copy_from_slice(play.pixels());
                }
            }
            assert!(play.pixels() != initial);
            assert!(play.engine.world().tick.abs_diff(35) <= 1);
            (frames, distinct, play.pose())
        };
        let (frames, distinct, pose) = run(60);
        assert_eq!(frames, 60);
        assert!(distinct > 35, "moving view should change between Doom tics");
        assert_eq!(run(120), (frames, distinct, pose));
    }

    #[test]
    fn use_tap_survives_until_a_tic_but_not_across_a_suspension() {
        let mut play = Play::new().unwrap();
        let tap = PlayerAction {
            buttons: neurodoom::Button::Use.into(),
            ..Default::default()
        };
        assert!(!play.advance(0.005, tap).unwrap());
        play.advance(0.025, PlayerAction::default()).unwrap();
        assert!(
            play.engine
                .world()
                .player_state(play.player)
                .unwrap()
                .use_down
        );
        play.advance(0.03, PlayerAction::default()).unwrap();
        assert!(
            !play
                .engine
                .world()
                .player_state(play.player)
                .unwrap()
                .use_down
        );
        play.advance(0.001, tap).unwrap();
        let tics = play.engine.world().tick;
        assert!(!play.advance(20.0, PlayerAction::default()).unwrap());
        play.advance(0.03, PlayerAction::default()).unwrap();
        assert_eq!(play.engine.world().tick, tics + 1);
        assert!(
            !play
                .engine
                .world()
                .player_state(play.player)
                .unwrap()
                .use_down
        );
    }

    #[test]
    fn pistol_sound_tracks_ammo_consumption_not_the_held_button() {
        let mut play = Play::new().unwrap();
        play.engine
            .world_mut()
            .player_state_mut(play.player)
            .unwrap()
            .ammo[0] = 3;
        let fire = PlayerAction {
            buttons: neurodoom::Button::Attack.into(),
            ..Default::default()
        };
        let mut shots = 0;
        for _ in 0..100 {
            play.advance(1.0 / TICS_PER_SECOND, fire).unwrap();
            shots += play
                .cues
                .effects
                .iter()
                .filter(|&&cue| cue == super::super::audio::Effect::Pistol)
                .count();
        }
        assert_eq!(
            play.engine.world().player_state(play.player).unwrap().ammo[0],
            0
        );
        assert_eq!(shots, 3, "cooldown and empty attempts stay silent");
    }

    #[test]
    fn all_bundled_maps_have_a_playable_start_and_music_and_secret_returns_follow_the_episode() {
        let mut play = Play::new().unwrap();
        for episode in 1..=4 {
            for level in 1..=9 {
                play.load(Map(episode, level), false).unwrap();
                assert!(!play.dead());
                let name = format!("D_{}", play.map_name);
                assert!(
                    play.lump(&name)
                        .and_then(super::super::music::Track::parse)
                        .is_some(),
                    "{name} must be a playable MIDI score"
                );
            }
        }
        assert!(Map(4, 8).next(LevelExit::Normal).is_none());
        assert!(Map(1, 3).next(LevelExit::Secret) == Some(Map(1, 9)));
        assert!(Map(1, 9).next(LevelExit::Normal) == Some(Map(1, 4)));
    }
}
