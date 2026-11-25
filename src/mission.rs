//! One timed coordinate mission at a time; only actual landing events can complete it.

use crate::{
    game::HUB_ENTRY,
    world::{Cell, Terrain, mix},
};
use bevy::prelude::*;

pub fn distance(from: Cell, to: Cell) -> u64 {
    from[0]
        .wrapping_sub(to[0])
        .unsigned_abs()
        .max(from[1].wrapping_sub(to[1]).unsigned_abs())
}

#[derive(Resource, Debug)]
pub struct Mission {
    pub target: Cell,
    pub elapsed: f64,
    pub completed: u64,
    pub last_duration: Option<f64>,
    pub last_landing: Option<Cell>,
    pub completion_age: f64,
}

impl Mission {
    pub fn new(terrain: &Terrain, origin: Cell) -> Self {
        Self::fixed(Self::choose_target(terrain, origin, 0))
    }

    pub fn fixed(target: Cell) -> Self {
        Self {
            target,
            elapsed: 0.0,
            completed: 0,
            last_duration: None,
            last_landing: None,
            completion_age: 10.0,
        }
    }

    fn choose_target(terrain: &Terrain, origin: Cell, serial: u64) -> Cell {
        let candidates: Vec<_> = terrain
            .reachable(origin, 24)
            .into_iter()
            .filter(|cell| *cell != HUB_ENTRY && (10..=20).contains(&distance(origin, *cell)))
            .collect();
        // Runtime origins remain in the connected lane network's component:
        // start there, move through free cells, and select only reachable targets.
        assert!(
            !candidates.is_empty(),
            "mission origin must have a reachable 10–20 cell target"
        );
        let choice = mix(terrain.seed()
            ^ serial.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ origin[0] as u64
            ^ (origin[1] as u64).rotate_left(23));
        candidates[choice as usize % candidates.len()]
    }

    pub fn advance_clock(&mut self, seconds: f64) {
        let seconds = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            0.0
        };
        self.elapsed += seconds;
        self.completion_age += seconds;
    }

    pub fn complete(&mut self, landing: Cell) {
        self.last_duration = Some(self.elapsed);
        self.last_landing = Some(landing);
        self.elapsed = 0.0;
        self.completed += 1;
        self.completion_age = 0.0;
    }

    /// Journey time includes unfocused time; only exact logical landings complete it.
    pub fn update(&mut self, seconds: f64, landings: &[Cell], terrain: &Terrain) {
        self.advance_clock(seconds);
        for &landing in landings {
            if landing != self.target {
                continue;
            }
            self.complete(landing);
            self.target = Self::choose_target(terrain, landing, self.completed);
        }
    }
}

pub fn duration_label(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_replacement_is_free_reachable_and_ten_to_twenty_cells_away() {
        for seed in [0, 1, 42, 99, crate::world::DEFAULT_SEED] {
            let terrain = Terrain::new(seed);
            let mut origin = [0, 0];
            let mut mission = Mission::new(&terrain, origin);
            for serial in 0..20 {
                let target = mission.target;
                assert_ne!(target, origin);
                assert_ne!(target, HUB_ENTRY);
                assert!(!terrain.blocked(target));
                assert!((10..=20).contains(&distance(origin, target)));
                assert!(terrain.route(origin, target, 24).is_some());
                mission.update(1.0, &[target], &terrain);
                assert_eq!(mission.completed, serial + 1);
                origin = target;
            }
        }
    }

    #[test]
    fn journey_target_selection_always_excludes_the_fixed_hub_entry() {
        // Both 0:0 and 1:0 are reachable, at an eligible distance. Only 1:0 may
        // be selected, on initial creation and every replacement serial.
        let terrain = Terrain::fixed((0..=11).map(|x| [x, 0]));
        assert!((10..=20).contains(&distance([11, 0], HUB_ENTRY)));
        for serial in 0..32 {
            assert_eq!(Mission::choose_target(&terrain, [11, 0], serial), [1, 0]);
        }
        assert_eq!(Mission::new(&terrain, [11, 0]).target, [1, 0]);
    }

    #[test]
    fn elapsed_duration_is_recorded_and_only_exact_landings_complete() {
        let terrain = Terrain::new(42);
        let mut mission = Mission::new(&terrain, [0, 0]);
        let target = mission.target;
        mission.update(62.5, &[[0, 0]], &terrain);
        assert_eq!(mission.completed, 0);
        assert_eq!(mission.elapsed, 62.5);
        mission.update(1.25, &[target], &terrain);
        assert_eq!(mission.completed, 1);
        assert_eq!(mission.last_duration, Some(63.75));
        assert_eq!(mission.elapsed, 0.0);
        assert_ne!(mission.target, target);
        mission.update(7.0, &[target], &terrain);
        assert_eq!(mission.completed, 1);
        assert_eq!(mission.elapsed, 7.0);
        let next = mission.target;
        mission.update(3.0, &[next], &terrain);
        assert_eq!(mission.last_duration, Some(10.0));
        assert_eq!(mission.completed, 2);
    }

    #[test]
    fn time_labels_and_grid_distance_are_unambiguous() {
        assert_eq!(duration_label(0.0), "0:00");
        assert_eq!(duration_label(63.75), "1:03");
        assert_eq!(distance([-2, 5], [3, -4]), 9);
    }
}
