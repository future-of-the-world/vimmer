//! Retained, opaque ink tiles for wide Canvas drawing and playback.
use super::{CELL, Cell, DIRECTIONS, Paths, Vec2};
use std::collections::{HashMap, HashSet, VecDeque};

const TILE: i64 = 32;
const JOURNAL_LIMIT: usize = 512;
const MAX_INDEX_MARKS: usize = 64 * 1024;
const MAX_INDEX_TILES: usize = 1024;
const MOBILE_VIEW_TILES: u64 = 128;
// At 4 px per cell even a 1920×1080 desktop can exceed the mobile limit.
const DESKTOP_VIEW_TILES: u64 = 1024;

type Tile = Cell;

fn tile(anchor: Cell) -> Tile {
    anchor.map(|n| n.div_euclid(TILE) * TILE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Mark {
    Edge(Cell, Cell),
    Dots(Cell),
    Seed,
}

impl Mark {
    fn tile(self) -> Tile {
        tile(match self {
            Self::Edge(anchor, _) | Self::Dots(anchor) => anchor,
            Self::Seed => [0, 0],
        })
    }
}

/// Record mark identities, not ink payloads. Cloned playback states carry this
/// history with the same revision as their public ink snapshot.
#[derive(Clone, Debug, Default)]
pub(super) struct Changes {
    discarded: u64,
    marks: VecDeque<(u64, Mark)>,
}

impl Changes {
    pub(super) fn cleared(revision: u64) -> Self {
        Self {
            discarded: revision,
            ..Self::default()
        }
    }

    pub(super) fn record(&mut self, revision: u64, anchor: Cell, end: Option<Cell>) {
        let mark = end.map_or(Mark::Dots(anchor), |end| Mark::Edge(anchor, end));
        if let Some((last, same)) = self.marks.back_mut()
            && *same == mark
        {
            *last = revision;
            return;
        }
        if self.marks.len() == JOURNAL_LIMIT {
            self.discarded = self.marks.pop_front().unwrap().0;
        }
        self.marks.push_back((revision, mark));
    }

    fn since(&self, previous: u64, current: u64) -> Option<impl Iterator<Item = Mark> + '_> {
        let age = current.wrapping_sub(previous);
        let history = current.wrapping_sub(self.discarded);
        (age <= history).then(|| {
            self.marks
                .iter()
                .filter_map(move |&(at, mark)| (current.wrapping_sub(at) < age).then_some(mark))
        })
    }
}

fn phases(ink: &Paths) -> impl Iterator<Item = (usize, &Paths)> {
    std::iter::once((0, ink)).chain(
        ink.shifted
            .iter()
            .map(|([x, y], p)| (usize::from(*x) + usize::from(*y) * 2, p.as_ref())),
    )
}

type TileMarks = [HashSet<Mark>; 4];

#[derive(Default)]
struct Index {
    snapshot: Option<(u64, [Option<u64>; 4])>,
    occupied: HashMap<Tile, TileMarks>,
    marks: usize,
    dirty: HashSet<Tile>,
}

impl Index {
    fn insert(&mut self, phase: usize, mark: Mark) -> Result<(), ()> {
        let tile = mark.tile();
        self.marks += usize::from(self.occupied.entry(tile).or_default()[phase].insert(mark));
        if self.marks > MAX_INDEX_MARKS || self.occupied.len() > MAX_INDEX_TILES {
            return Err(());
        }
        Ok(())
    }
}

impl Index {
    /// `Ok(true)` invalidates all existing meshes (new drawing, clear, or a gap
    /// in the journal). On overflow, do not draw a partial overview.
    fn sync(&mut self, ink: &Paths, attempt: u64) -> Result<bool, ()> {
        let mut revisions = [None; 4];
        for (i, p) in phases(ink) {
            revisions[i] = Some(p.revision());
        }
        self.dirty.clear();
        if self.snapshot == Some((attempt, revisions)) {
            return Ok(false);
        }
        let old = self.snapshot.replace((attempt, revisions));
        if let Some((scene, previous)) = old
            && scene == attempt
            && previous
                .iter()
                .zip(revisions)
                .all(|(a, b)| a.is_none() || b.is_some())
            && phases(ink).all(|(i, p)| {
                p.tile_changes
                    .since(previous[i].unwrap_or(0), p.revision())
                    .is_some()
            })
        {
            for (i, p) in phases(ink) {
                for mark in p
                    .tile_changes
                    .since(previous[i].unwrap_or(0), p.revision())
                    .unwrap()
                {
                    self.insert(i, mark)?;
                    self.dirty.insert(mark.tile());
                }
            }
            return Ok(false);
        }
        self.occupied.clear();
        self.marks = 0;
        for (i, p) in phases(ink) {
            for mark in p
                .edges
                .iter()
                .chain(p.tips.keys())
                .map(|&(a, b)| Mark::Edge(a, b))
                .chain(p.dots.keys().copied().map(Mark::Dots))
                .chain((i == 0 && !p.hide_spawn).then_some(Mark::Seed))
            {
                self.insert(i, mark)?;
            }
        }
        Ok(true)
    }
}

fn view_tiles(origin: Cell, bounds: [i32; 4], mobile: bool) -> Option<(Cell, Cell)> {
    let [l, r, b, t] = bounds.map(i64::from);
    let min = tile([origin[0].checked_add(l)?, origin[1].checked_add(b)?]);
    let max = tile([origin[0].checked_add(r)?, origin[1].checked_add(t)?]);
    let width = max[0].checked_sub(min[0])? as u64 / TILE as u64 + 1;
    let height = max[1].checked_sub(min[1])? as u64 / TILE as u64 + 1;
    let limit = if mobile {
        MOBILE_VIEW_TILES
    } else {
        DESKTOP_VIEW_TILES
    };
    (width.saturating_mul(height) <= limit).then_some((min, max))
}

fn local_ink(ink: &Paths, tile: Tile, marks: &TileMarks) -> Vec<(Vec2, Vec2)> {
    let mut segments = Vec::with_capacity(marks.iter().map(HashSet::len).sum());
    let point = |[x, y]: Cell| {
        Vec2::new(
            x.wrapping_sub(tile[0]) as f32,
            y.wrapping_sub(tile[1]) as f32,
        )
    };
    for (phase, path) in phases(ink) {
        let shift = Vec2::new((phase & 1) as f32, (phase >> 1) as f32) * 0.5;
        let mut segment = |a: Vec2, b: Vec2| {
            // Shifted ink uses the same zero-length filter as Paths::segments.
            if phase == 0 || a != b {
                let pixels = |p: Vec2| (p + shift) * CELL + Vec2::Y * 30.0;
                segments.push((pixels(a), pixels(b)));
            }
        };
        for &mark in &marks[phase] {
            match mark {
                Mark::Seed => segment(point([0, 0]), point([0, 0])),
                Mark::Dots(a) => {
                    if phase == 0
                        && let Some(dots) = path.dots.get(&a)
                    {
                        for fraction in dots {
                            let p = point(a) + Vec2::from_array(fraction.map(f32::from_bits));
                            segment(p, p);
                        }
                    }
                }
                Mark::Edge(a, b) => {
                    let delta = [b[0].wrapping_sub(a[0]), b[1].wrapping_sub(a[1])];
                    // The original sampler looks up only these canonical directions.
                    if !DIRECTIONS.contains(&delta) {
                        continue;
                    }
                    let d = Vec2::new(delta[0] as f32, delta[1] as f32);
                    let p = point(a);
                    if path.edges.contains(&(a, b)) {
                        segment(p, p + d);
                    } else if let Some(&[left, right]) = path.tips.get(&(a, b)) {
                        if left > 0.0 {
                            segment(p, p + d * left);
                        }
                        if right > 0.0 {
                            segment(p + d * (1.0 - right), p + d);
                        }
                    }
                }
            }
        }
    }
    segments
}

pub(super) use render::ActiveTiles;
pub(crate) use render::TileInk;

mod render {
    use super::*;
    use crate::{art, profile, world};
    use bevy::prelude::*;

    #[derive(Component)]
    pub(crate) struct TileInk;

    pub(in crate::ink) struct ActiveTiles {
        layer: Entity,
        material: Handle<ColorMaterial>,
        enabled: bool,
        blocked_attempt: Option<u64>,
        index: Index,
        resident: HashMap<Tile, Option<(Entity, Handle<Mesh>)>>,
    }

    impl ActiveTiles {
        pub(in crate::ink) fn new(layer: Entity, material: Handle<ColorMaterial>) -> Self {
            #[cfg(not(target_arch = "wasm32"))]
            let force_mesh = false;
            #[cfg(target_arch = "wasm32")]
            let force_mesh = js_sys::Reflect::get(&js_sys::global(), &"location".into())
                .and_then(|location| js_sys::Reflect::get(&location, &"search".into()))
                .ok()
                .and_then(|search| search.as_string())
                .is_some_and(|query| {
                    query
                        .trim_start_matches('?')
                        .split('&')
                        .any(|p| p == "live-ink=mesh")
                });
            Self {
                layer,
                material,
                enabled: !force_mesh,
                blocked_attempt: None,
                index: Index::default(),
                resident: HashMap::new(),
            }
        }

        pub(in crate::ink) fn retained(&self, attempt: u64) -> bool {
            self.index
                .snapshot
                .is_some_and(|(scene, _)| scene == attempt)
        }

        fn retire(&mut self, commands: &mut Commands) {
            for (entity, _) in self.resident.drain().filter_map(|(_, data)| data) {
                commands.entity(entity).despawn();
            }
        }

        pub(in crate::ink) fn clear(&mut self, commands: &mut Commands) {
            self.retire(commands);
            self.index = Index::default();
        }

        #[allow(clippy::too_many_arguments)]
        pub(in crate::ink) fn update(
            &mut self,
            commands: &mut Commands,
            meshes: &mut Assets<Mesh>,
            transforms: &mut Query<&mut Transform, With<TileInk>>,
            ink: &Paths,
            attempt: u64,
            origin: Cell,
            bounds: [i32; 4],
            mobile: bool,
        ) -> bool {
            if !self.enabled || self.blocked_attempt == Some(attempt) {
                return false;
            }
            let Some((min, max)) = view_tiles(origin, bounds, mobile) else {
                self.clear(commands);
                return false;
            };
            let sync = self.index.sync(ink, attempt);
            match sync {
                Ok(false) => (),
                Ok(true) => self.retire(commands),
                Err(()) => {
                    self.clear(commands);
                    self.blocked_attempt = Some(attempt);
                    return false;
                }
            }
            let visible =
                |t: &Tile| (min[0]..=max[0]).contains(&t[0]) && (min[1]..=max[1]).contains(&t[1]);
            self.resident.retain(|t, data| {
                if visible(t) {
                    return true;
                }
                if let Some((entity, _)) = data {
                    commands.entity(*entity).despawn();
                }
                false
            });
            for x in (min[0]..=max[0]).step_by(TILE as usize) {
                for y in (min[1]..=max[1]).step_by(TILE as usize) {
                    let t = [x, y];
                    let Some(marks) = self.index.occupied.get(&t) else {
                        continue;
                    };
                    let place = (world::relative(t, origin) * CELL).extend(1.0);
                    let dirty = self.index.dirty.contains(&t) || !self.resident.contains_key(&t);
                    if dirty {
                        let segments = profile::timed(profile::Stage::WorldInkSample, || {
                            local_ink(ink, t, marks)
                        });
                        let old = self.resident.remove(&t).flatten();
                        let data = if segments.is_empty() {
                            if let Some((entity, _)) = old {
                                commands.entity(entity).despawn();
                            }
                            None
                        } else {
                            let mesh = profile::timed(profile::Stage::WorldInkMesh, || {
                                profile::built(
                                    profile::Stage::WorldInkMesh,
                                    art::ink_mesh(&segments),
                                )
                            });
                            if let Some((entity, handle)) = old {
                                *meshes.get_mut(&handle).expect("retained ink tile mesh") = mesh;
                                Some((entity, handle))
                            } else {
                                let handle = meshes.add(mesh);
                                let entity = commands
                                    .spawn((
                                        TileInk,
                                        ChildOf(self.layer),
                                        Mesh2d(handle.clone()),
                                        MeshMaterial2d(self.material.clone()),
                                        Transform::from_translation(place),
                                    ))
                                    .id();
                                Some((entity, handle))
                            }
                        };
                        self.resident.insert(t, data);
                    }
                    if let Some(Some((entity, _))) = self.resident.get(&t)
                        && let Ok(mut transform) = transforms.get_mut(*entity)
                        && transform.translation != place
                    {
                        transform.translation = place;
                    }
                }
            }
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{motion::CELL, world::Position};
    use bevy::math::Vec2;

    #[test]
    fn only_mutated_tiles_are_dirty_across_phases_and_cloned_playback_states() {
        let mut ink = Paths::without_spawn();
        let mut index = Index::default();
        ink.record([-65, 0], [1, 0]);
        assert_eq!(index.sync(&ink, 1), Ok(true));
        let mut next = ink.clone();
        next.record_exact(
            Position {
                cell: [31, 0],
                half: [1, 0],
            },
            [4, 0],
            1.0,
        );
        next.dot([100, -1], Vec2::ZERO);
        assert_eq!(index.sync(&next, 1), Ok(false));
        assert_eq!(index.dirty, HashSet::from([[0, 0], [32, 0], [96, -32]]));
        assert!(index.occupied.contains_key(&[-96, 0]));
        assert_eq!(index.sync(&next, 1), Ok(false));
        assert!(index.dirty.is_empty());
        next.clear();
        next.dot([0, 1], Vec2::ZERO);
        assert_eq!(index.sync(&next, 1), Ok(true));
        assert_eq!(
            index.occupied.keys().copied().collect::<Vec<_>>(),
            vec![[0, 0]]
        );
    }

    #[test]
    fn journal_coalesces_and_reports_unrecoverable_gaps() {
        let mut changes = Changes::default();
        for rev in 1..=100 {
            changes.record(rev, [-1, 0], None);
        }
        assert_eq!(
            changes
                .since(0, 100)
                .unwrap()
                .map(Mark::tile)
                .collect::<Vec<_>>(),
            vec![[-32, 0]]
        );
        for i in 1..=JOURNAL_LIMIT {
            changes.record(100 + i as u64, [i as i64 * TILE, 0], None);
        }
        let now = 100 + JOURNAL_LIMIT as u64;
        assert!(changes.since(99, now).is_none());
        assert_eq!(changes.since(100, now).unwrap().count(), JOURNAL_LIMIT);
    }

    #[test]
    fn tiled_ink_matches_view_samples_through_seams_and_origin_rebases() {
        let mut ink = Paths::without_spawn();
        ink.record([-40, -1], [92, 0]);
        ink.record_exact(
            Position {
                cell: [-34, 30],
                half: [1, 1],
            },
            [13, 13],
            0.94,
        );
        ink.record_progress([31, -1], [3, -3], 0.1);
        ink.dot([32, 0], Vec2::new(0.125, 0.25));
        let key = |(a, b): (Vec2, Vec2)| [a.x, a.y, b.x, b.y].map(|v| (v * 256.0).round() as i32);
        let mut index = Index::default();
        assert_eq!(index.sync(&ink, 0), Ok(true));
        for origin in [[0, 0], [7, -13], [-48, 47]] {
            let mut tiled: Vec<_> = index
                .occupied
                .iter()
                .flat_map(|(&t, marks)| {
                    let offset = crate::world::relative(t, origin) * CELL;
                    local_ink(&ink, t, marks)
                        .into_iter()
                        .map(move |(a, b)| key((a + offset, b + offset)))
                })
                .collect();
            tiled.sort_unstable();
            let mut full: Vec<_> = ink
                .visible(origin, [-128, 128, -128, 128])
                .into_iter()
                .map(key)
                .collect();
            full.sort_unstable();
            assert_eq!(tiled, full);
        }
        assert!(view_tiles([0, 0], [-160, 160, -140, 140], true).is_some());
        assert!(view_tiles([0, 0], [-400, 400, -400, 400], true).is_none());
        assert!(view_tiles([0, 0], [-400, 400, -400, 400], false).is_some());
        assert!(view_tiles([0, 0], [-800, 800, -800, 800], false).is_none());
        assert!(view_tiles([i64::MAX, 0], [-1, 1, -1, 1], false).is_none());
    }
}
