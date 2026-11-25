//! Opt-in, bounded diagnostic observations (`--features perf`).
//! Timings are nested wall durations, not additive CPU execution times. Mesh
//! bytes are mutated attribute/index payload estimates, not measured GPU RAM.

#[derive(Clone, Copy)]
#[repr(usize)]
pub enum Stage {
    #[cfg(feature = "perf")]
    Frame,
    MainPaint,
    ScenePaint,
    WorldGrid,
    WorldTerrain,
    WorldInkSample,
    WorldInkMesh,
    Lyon,
    Hud,
    Minimap,
    Fullmap,
    FullmapTerrain,
    FullmapSample,
    FullmapInk,
    FullmapTip,
    FullmapDynamic,
    Motion,
    NoneClone,
    NoneWork,
}

#[cfg(feature = "perf")]
mod enabled {
    use super::Stage;
    use crate::{
        Preferences,
        game::{Game, Mode},
        motion::{Motion, MotionMode},
    };
    use bevy::{mesh::Indices, platform::time::Instant, prelude::*};
    use serde::Serialize;
    use std::{
        collections::VecDeque,
        sync::{Mutex, OnceLock},
    };

    const LIMIT: usize = 4096;
    const NAMES: [&str; 19] = [
        "frame_update",
        "main_paint",
        "scene_paint",
        "world_grid",
        "world_terrain",
        "world_ink_sample",
        "world_ink_mesh",
        "lyon",
        "hud_layout",
        "normal_minimap",
        "fullmap_paint",
        "fullmap_terrain",
        "fullmap_sample",
        "fullmap_ink",
        "fullmap_tip",
        "fullmap_dynamic",
        "motion",
        "none_clone",
        "none_work",
    ];

    #[derive(Default)]
    struct Samples {
        values: VecDeque<f64>,
        calls: u64,
        total_ms: f64,
        meshes: u64,
        payload_bytes: u64,
        vertices: u64,
        indices: u64,
    }
    impl Samples {
        fn push(&mut self, milliseconds: f64) {
            self.calls += 1;
            self.total_ms += milliseconds;
            if self.values.len() == LIMIT {
                self.values.pop_front();
            }
            self.values.push_back(milliseconds);
        }
        fn summary(&self, name: &'static str) -> Summary {
            let mut sorted: Vec<_> = self.values.iter().copied().collect();
            sorted.sort_by(f64::total_cmp);
            let percentile = |p: f64| {
                (!sorted.is_empty())
                    .then(|| sorted[((sorted.len() as f64 * p).ceil() as usize).saturating_sub(1)])
            };
            Summary {
                name,
                calls: self.calls,
                total_ms: self.total_ms,
                retained: sorted.len(),
                p50_ms: percentile(0.5),
                p95_ms: percentile(0.95),
                p99_ms: percentile(0.99),
                max_ms: sorted.last().copied(),
                meshes: self.meshes,
                payload_bytes: self.payload_bytes,
                vertices: self.vertices,
                indices: self.indices,
            }
        }
    }
    #[derive(Serialize)]
    struct Summary {
        name: &'static str,
        calls: u64,
        total_ms: f64,
        retained: usize,
        p50_ms: Option<f64>,
        p95_ms: Option<f64>,
        p99_ms: Option<f64>,
        max_ms: Option<f64>,
        meshes: u64,
        payload_bytes: u64,
        vertices: u64,
        indices: u64,
    }
    // Integer centerline identity only; framing and fractional projection remain geometry concerns.
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct SampleKey {
        generation: u64,
        revision: u64,
        origin: [i64; 2],
        bounds: [[i64; 2]; 2],
    }
    impl SampleKey {
        fn overlap_anchors(self, other: Self) -> u64 {
            let shared_axis = |axis: usize| {
                let length = |key: Self| key.bounds[1][axis] - key.bounds[0][axis] + 1;
                let low = |key: Self| key.origin[axis].wrapping_add(key.bounds[0][axis]);
                let a = length(self);
                let b = length(other);
                let delta = low(other).wrapping_sub(low(self));
                // The admitted intervals are small. A signed displacement can overlap
                // only in (-b, a), including across the signed coordinate boundary.
                // Reject far windows before adding b to avoid overflow.
                if a <= 0 || b <= 0 || delta <= -b || delta >= a {
                    0
                } else {
                    (a.min(delta + b) - delta.max(0)) as u64
                }
            };
            shared_axis(0) * shared_axis(1)
        }
    }
    #[derive(Default, Serialize)]
    struct AnchorCounts {
        requests: u64,
        overlap_anchors: u64,
        new_anchors: u64,
    }
    #[derive(Default, Serialize)]
    struct AnchorOverlap {
        starting_previous_request_present: bool,
        cold_or_post_inactivity: AnchorCounts,
        generation_changed: AnchorCounts,
        ink_revision_changed: AnchorCounts,
        eligible_equal_key: AnchorCounts,
        eligible_changed_key: AnchorCounts,
    }
    impl AnchorOverlap {
        fn request(&mut self, previous: Option<SampleKey>, key: SampleKey, q: u64) {
            let (counts, overlap) = match previous {
                None => (&mut self.cold_or_post_inactivity, 0),
                Some(old) if old.generation != key.generation => (&mut self.generation_changed, 0),
                Some(old) if old.revision != key.revision => (&mut self.ink_revision_changed, 0),
                Some(old) if old == key => (&mut self.eligible_equal_key, q),
                Some(old) => (&mut self.eligible_changed_key, old.overlap_anchors(key)),
            };
            counts.requests += 1;
            counts.overlap_anchors += overlap;
            counts.new_anchors += q - overlap;
        }
    }
    #[derive(Clone, Copy)]
    struct Resident {
        key: SampleKey,
        n: u64,
        capacity: u64,
        q: u64,
        bytes: u64,
    }
    #[derive(Default, Serialize)]
    struct Range {
        sum: u64,
        min: Option<u64>,
        max: u64,
    }
    impl Range {
        fn add(&mut self, value: u64) {
            self.sum += value;
            self.min = Some(self.min.map_or(value, |old| old.min(value)));
            self.max = self.max.max(value);
        }
    }
    #[derive(Default, Serialize)]
    struct FieldChanges {
        generation: u64,
        ink_revision: u64,
        integer_origin: u64,
        inclusive_bounds: u64,
    }
    #[derive(Default, Serialize)]
    struct MissReasons {
        cold_or_post_inactivity: u64,
        generation: u64,
        ink_revision: u64,
        integer_origin: u64,
        inclusive_bounds: u64,
        same_key_retention_ineligible: u64,
    }
    #[derive(Default, Serialize)]
    struct CensusTotals {
        active_projected_rust_frames: u64,
        requests: u64,
        matching_key_opportunities: u64,
        predicted_hits: u64,
        predicted_misses: u64,
        empty_predicted_hits: u64,
        nonempty_eligible_admissions: u64,
        empty_key_only_admissions: u64,
        capacity_rejected_admissions: u64,
        invariant_failures: u64,
        inactivity_releases: u64,
        measurement_resets: u64,
        starting_resident_present: bool,
        starting_modeled_retained_payload_bytes: u64,
        requested_window_anchors_q: Range,
        observed_segments_n: Range,
        observed_capacity_c: Range,
        window_anchors_associated_with_predicted_hits: u64,
        max_observed_length_bytes: u64,
        max_observed_capacity_bytes: u64,
        max_modeled_retained_payload_bytes: u64,
        nonexclusive_previous_request_field_changes: FieldChanges,
        exclusive_predicted_miss_reasons: MissReasons,
        sample_total_ms: f64,
        predicted_hit_sample_ms: f64,
        predicted_miss_sample_ms: f64,
        matching_key_sample_ms: f64,
        diagnostic_bookkeeping_ms: f64,
    }
    // Metadata only: no sampled payload is retained, even on a predicted hit.
    #[derive(Default)]
    struct Census {
        previous: Option<SampleKey>,
        resident: Option<Resident>,
        totals: CensusTotals,
        anchor_overlap: Option<AnchorOverlap>,
    }
    const SEGMENT_BYTES: u64 = size_of::<(Vec2, Vec2)>() as u64;
    const NEW_METADATA_BYTES: usize = size_of::<Census>() + NAMES.len() * size_of::<f64>();
    const _: () = assert!(NEW_METADATA_BYTES <= 4096);
    impl Census {
        fn frame(&mut self, active: bool) {
            if active {
                self.totals.active_projected_rust_frames += 1;
            } else {
                if self.previous.is_some() || self.resident.is_some() {
                    self.totals.inactivity_releases += 1;
                }
                self.previous = None;
                self.resident = None;
            }
        }
        fn reset(&mut self) {
            self.totals = CensusTotals {
                measurement_resets: 1,
                starting_resident_present: self.resident.is_some(),
                starting_modeled_retained_payload_bytes: self.resident.map_or(0, |r| r.bytes),
                max_modeled_retained_payload_bytes: self.resident.map_or(0, |r| r.bytes),
                ..default()
            };
            if let Some(overlap) = &mut self.anchor_overlap {
                *overlap = AnchorOverlap {
                    starting_previous_request_present: self.previous.is_some(),
                    ..default()
                };
            }
        }
        fn request(&mut self, key: SampleKey, q: u64, n: u64, capacity: u64, ms: f64) {
            if let Some(overlap) = &mut self.anchor_overlap {
                overlap.request(self.previous, key, q);
            }
            let t = &mut self.totals;
            t.requests += 1;
            t.sample_total_ms += ms;
            t.requested_window_anchors_q.add(q);
            t.observed_segments_n.add(n);
            t.observed_capacity_c.add(capacity);
            t.max_observed_length_bytes = t.max_observed_length_bytes.max(n * SEGMENT_BYTES);
            t.max_observed_capacity_bytes =
                t.max_observed_capacity_bytes.max(capacity * SEGMENT_BYTES);
            if self.previous == Some(key) {
                t.matching_key_opportunities += 1;
                t.matching_key_sample_ms += ms;
            }
            if let Some(old) = self.previous {
                let c = &mut t.nonexclusive_previous_request_field_changes;
                c.generation += u64::from(old.generation != key.generation);
                c.ink_revision += u64::from(old.revision != key.revision);
                c.integer_origin += u64::from(old.origin != key.origin);
                c.inclusive_bounds += u64::from(old.bounds != key.bounds);
            }
            if let Some(resident) = self.resident.filter(|r| r.key == key) {
                t.predicted_hits += 1;
                t.empty_predicted_hits += u64::from(resident.n == 0);
                t.predicted_hit_sample_ms += ms;
                t.window_anchors_associated_with_predicted_hits += q;
                if resident.n != n {
                    t.invariant_failures += 1;
                    self.resident = None;
                }
            } else {
                t.predicted_misses += 1;
                t.predicted_miss_sample_ms += ms;
                let reasons = &mut t.exclusive_predicted_miss_reasons;
                match self.previous {
                    None => reasons.cold_or_post_inactivity += 1,
                    Some(old) if old.generation != key.generation => reasons.generation += 1,
                    Some(old) if old.revision != key.revision => reasons.ink_revision += 1,
                    Some(old) if old.origin != key.origin => reasons.integer_origin += 1,
                    Some(old) if old.bounds != key.bounds => reasons.inclusive_bounds += 1,
                    Some(_) => reasons.same_key_retention_ineligible += 1,
                }
                self.resident = None;
                if n == 0 || (capacity >= n && n <= 32 * q + 1 && capacity <= 2 * n) {
                    let bytes = if n == 0 { 0 } else { capacity * SEGMENT_BYTES };
                    self.resident = Some(Resident {
                        key,
                        n,
                        capacity: if n == 0 { 0 } else { capacity },
                        q,
                        bytes,
                    });
                    t.empty_key_only_admissions += u64::from(n == 0);
                    t.nonempty_eligible_admissions += u64::from(n != 0);
                    t.max_modeled_retained_payload_bytes =
                        t.max_modeled_retained_payload_bytes.max(bytes);
                } else {
                    t.capacity_rejected_admissions += 1;
                    if capacity < n || n > 32 * q + 1 {
                        t.invariant_failures += 1;
                    }
                }
            }
            self.previous = Some(key);
        }
        fn snapshot(&self) -> serde_json::Value {
            let t = &self.totals;
            let f = t.active_projected_rust_frames;
            serde_json::json!({
                "scope": "split_lean_settled",
                "totals": t,
                "anchor_overlap": self.anchor_overlap,
                "ending_resident_present": self.resident.is_some(),
                "ending_modeled_retained_payload_bytes": self.resident.map_or(0, |r| r.bytes),
                "ending_resident_original_n_c_q": self.resident.map(|r| [r.n, r.capacity, r.q]),
                "actual_retained_sample_bytes": 0,
                "persistent_metadata_bytes_including_stage_totals": NEW_METADATA_BYTES,
                "sampling_ms_per_active_projected_rust_frame": (f != 0).then(|| t.sample_total_ms / f as f64),
                "optimistic_remaining_sampling_ms_per_active_projected_rust_frame": (f != 0).then(|| (t.sample_total_ms - t.predicted_hit_sample_ms) / f as f64),
                "optimistic_avoidable_sampling_fraction": (t.sample_total_ms > 0.0).then(|| t.predicted_hit_sample_ms / t.sample_total_ms)
            })
        }
    }
    pub fn settled_sample(
        generation: u64,
        revision: u64,
        projection: crate::map_view::Projection,
        work: impl FnOnce() -> Vec<(Vec2, Vec2)>,
    ) -> Vec<(Vec2, Vec2)> {
        let start = Instant::now();
        let result = work();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let bookkeeping = Instant::now();
        with(|s| {
            s.stages[Stage::FullmapSample as usize].push(ms);
            s.census.request(
                SampleKey {
                    generation,
                    revision,
                    origin: projection.origin,
                    bounds: projection.visible(),
                },
                // Q is the unique integer window lattice before phase expansion.
                projection.sample_count() as u64,
                result.len() as u64,
                result.capacity() as u64,
                ms,
            );
        });
        let ms = bookkeeping.elapsed().as_secs_f64() * 1000.0;
        with(|s| s.census.totals.diagnostic_bookkeeping_ms += ms);
        result
    }
    #[derive(Default, Serialize)]
    struct View {
        logical: [f32; 2],
        physical: [u32; 2],
        scale_factor: f32,
        camera_area: Option<[f32; 2]>,
        msaa_samples: u32,
    }
    #[derive(Serialize)]
    struct MapView {
        origin: [String; 2],
        center: [f32; 2],
        pitch: f32,
        visible: [[i64; 2]; 2],
        settled_segments: usize,
    }
    #[derive(Serialize)]
    struct LevelState {
        index: usize,
        id: String,
        max_moves: u64,
        target: [String; 2],
    }
    #[derive(Default, Serialize)]
    struct PublicState {
        mode: &'static str,
        motion: &'static str,
        cell: [String; 2],
        half: [u8; 2],
        moving: bool,
        recording: bool,
        replaying: bool,
        fullmap: bool,
        generation: u64,
        attempt: u64,
        level: Option<LevelState>,
        moves: u64,
        transitioning: bool,
        ink_revision: u64,
        pen_down: bool,
        minimap_size: i8,
    }
    #[derive(Default)]
    struct Store {
        stages: [Samples; 19],
        frame_start: Option<Instant>,
        frames: u64,
        measurement_epoch: u64,
        view: View,
        public: PublicState,
        ink: crate::ink::InkInventory,
        map_framing: &'static str,
        map_view: Option<MapView>,
        census: Census,
    }
    fn with<T>(f: impl FnOnce(&mut Store) -> T) -> T {
        static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
        f(&mut STORE
            .get_or_init(|| Mutex::new(Store::default()))
            .lock()
            .unwrap_or_else(|e| e.into_inner()))
    }
    pub struct Span {
        stage: Stage,
        start: Instant,
    }
    impl Drop for Span {
        fn drop(&mut self) {
            let ms = self.start.elapsed().as_secs_f64() * 1000.0;
            with(|s| s.stages[self.stage as usize].push(ms));
        }
    }
    pub fn span(stage: Stage) -> Span {
        Span {
            stage,
            start: Instant::now(),
        }
    }
    pub fn begin_frame() {
        with(|s| s.frame_start = Some(Instant::now()));
    }
    pub fn end_frame() {
        with(|s| {
            if let Some(start) = s.frame_start.take() {
                s.stages[Stage::Frame as usize].push(start.elapsed().as_secs_f64() * 1000.0);
                s.frames += 1;
            }
        });
    }
    pub fn record_mesh(stage: Stage, mesh: &Mesh) {
        let (indices, index_bytes) = match mesh.indices() {
            Some(Indices::U16(v)) => (v.len(), v.len() * 2),
            Some(Indices::U32(v)) => (v.len(), v.len() * 4),
            None => (0, 0),
        };
        let attributes: usize = mesh.attributes().map(|(_, v)| v.get_bytes().len()).sum();
        with(|s| {
            let stage = &mut s.stages[stage as usize];
            stage.meshes += 1;
            stage.payload_bytes += (attributes + index_bytes) as u64;
            stage.vertices += mesh.count_vertices() as u64;
            stage.indices += indices as u64;
        });
    }
    pub fn view(
        window: Single<&Window>,
        camera: Single<(&Projection, &Msaa), With<Camera2d>>,
        game: Res<Game>,
        levels: Res<crate::level::Levels>,
        motion: Res<Motion>,
        prefs: Res<Preferences>,
        map: Res<crate::map_view::MapState>,
    ) {
        let (projection, msaa) = camera.into_inner();
        with(|s| {
            s.view = View {
                logical: [window.width(), window.height()],
                physical: [window.physical_width(), window.physical_height()],
                scale_factor: window.scale_factor(),
                msaa_samples: msaa.samples(),
                camera_area: match projection {
                    Projection::Orthographic(p) => Some(p.area.size().to_array()),
                    _ => None,
                },
            };
            s.map_framing = match map.framing {
                crate::map_view::Framing::Overview => "overview",
                crate::map_view::Framing::Follow => "follow",
                crate::map_view::Framing::Inspect => "inspect",
            };
            let position = motion.exact_position();
            s.ink = motion.ink.inventory();
            s.public = PublicState {
                mode: match game.mode {
                    Mode::Hub => "hub",
                    Mode::Journey => "journey",
                    Mode::Palette => "palette",
                    Mode::Level(_) => "level",
                },
                motion: match motion.current_motion(prefs.motion) {
                    MotionMode::Full => "full",
                    MotionMode::Reduced => "reduced",
                    MotionMode::None => "none",
                },
                cell: position.cell.map(|n| n.to_string()),
                half: position.half,
                moving: motion.moving(),
                recording: motion.recording(),
                replaying: motion.replaying(),
                fullmap: map.active,
                generation: game.revision,
                attempt: game.attempt,
                level: match game.mode {
                    Mode::Level(index) => levels.0.get(index).map(|level| LevelState {
                        index,
                        id: level.id.clone(),
                        max_moves: level.max_moves,
                        target: level.target.map(|n| n.to_string()),
                    }),
                    _ => None,
                },
                moves: motion.moves(),
                transitioning: game.transitioning(),
                ink_revision: motion.ink.revision(),
                pen_down: motion.counter_draws_ink(),
                minimap_size: prefs.minimap_size,
            };
        });
    }
    pub fn fullmap_view(projection: Option<crate::map_view::Projection>, settled_segments: usize) {
        with(|s| {
            let start = Instant::now();
            s.census.frame(projection.is_some());
            s.census.totals.diagnostic_bookkeeping_ms += start.elapsed().as_secs_f64() * 1000.0;
            s.map_view = projection.map(|p| MapView {
                origin: p.origin.map(|n| n.to_string()),
                center: p.center.to_array(),
                pitch: p.pitch,
                visible: p.visible(),
                settled_segments,
            });
        });
    }
    #[cfg(target_arch = "wasm32")]
    pub fn set_anchor_overlap(enabled: bool) {
        with(|s| {
            s.census.anchor_overlap = enabled.then(|| AnchorOverlap {
                starting_previous_request_present: s.census.previous.is_some(),
                ..default()
            });
        });
    }
    impl Store {
        fn reset(&mut self) {
            let view = std::mem::take(&mut self.view);
            let public = std::mem::take(&mut self.public);
            let ink = std::mem::take(&mut self.ink);
            let map_framing = self.map_framing;
            let map_view = self.map_view.take();
            let mut census = std::mem::take(&mut self.census);
            census.reset();
            // Distinct from the per-measurement census flag, which is always
            // set to 1 on reset and cannot detect a subsequent reset.
            *self = Store {
                measurement_epoch: self.measurement_epoch.wrapping_add(1),
                census,
                view,
                public,
                ink,
                map_framing,
                map_view,
                ..default()
            };
        }
    }
    pub fn reset() {
        with(Store::reset);
    }
    pub fn snapshot() -> String {
        with(|s| {
            serde_json::to_string(&serde_json::json!({
            "settled_sample_shadow_census": s.census.snapshot(),
            "measurement_epoch": s.measurement_epoch,
            "frames": s.frames, "retained_limit_per_stage": LIMIT, "view": s.view, "public": s.public, "map_framing": s.map_framing, "map_view": s.map_view,
            "public_ink_inventory": s.ink,
            "ink_builder": if cfg!(feature = "ink-primitives") { "primitives" } else { "lyon_union" },
            "map_builder": if cfg!(feature = "map-layers") { "split_lean" } else { "shared_packed" },
            "stages": s.stages.iter().zip(NAMES).map(|(v, name)| v.summary(name)).collect::<Vec<_>>()
        })).expect("finite diagnostic snapshot")
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn every_reset_advances_epoch_even_when_census_flag_stays_one() {
            let mut s = Store::default();
            for expected in 1..=3 {
                s.frames = 17;
                s.reset();
                assert_eq!(s.measurement_epoch, expected);
                assert_eq!(s.frames, 0);
                assert_eq!(s.census.totals.measurement_resets, 1);
            }
        }

        fn key() -> SampleKey {
            SampleKey {
                generation: 1,
                revision: 2,
                origin: [0, 0],
                bounds: [[-2, -3], [2, 3]],
            }
        }
        #[test]
        fn admitted_anchor_intersection_matches_wrapped_set_oracle() {
            use std::collections::HashSet;
            let anchors = |k: SampleKey| -> HashSet<_> {
                let [[x0, y0], [x1, y1]] = k.bounds;
                (x0..=x1)
                    .flat_map(|x| (y0..=y1).map(move |y| crate::world::offset(k.origin, [x, y])))
                    .collect()
            };
            for origin in [[0, 0], [i64::MAX, i64::MIN], [i64::MIN, i64::MAX]] {
                let old = SampleKey { origin, ..key() };
                let a = anchors(old);
                for dx in [-7, -3, 0, 1, 6, i64::MIN, i64::MAX] {
                    for dy in [-8, -2, 0, 4, 8, i64::MIN, i64::MAX] {
                        for bounds in [old.bounds, [[-1, -4], [3, 1]], [[0, 0], [0, 0]]] {
                            let new = SampleKey {
                                origin: crate::world::offset(origin, [dx, dy]),
                                bounds,
                                ..old
                            };
                            let exact = a.intersection(&anchors(new)).count() as u64;
                            assert_eq!(old.overlap_anchors(new), exact);
                            assert_eq!(new.overlap_anchors(old), exact);
                        }
                    }
                }
            }
        }
        #[test]
        fn anchor_overlap_counts_partitions_without_modeling_a_resident() {
            let mut c = Census {
                anchor_overlap: Some(AnchorOverlap::default()),
                ..default()
            };
            let k = key();
            c.request(k, 35, 1, 4, 0.0); // Deliberately too much capacity for the old memo.
            assert!(c.resident.is_none());
            c.reset();
            let shifted = SampleKey {
                origin: [1, 0],
                ..k
            };
            c.request(shifted, 35, 1, 4, 0.0); // 28 overlap, 7 newly admitted.
            let rebase = SampleKey {
                bounds: [[-1, -3], [3, 3]],
                ..k
            };
            c.request(rebase, 35, 1, 4, 0.0); // Changed key but identical world anchors.
            c.request(rebase, 35, 1, 4, 0.0);
            let scene = SampleKey {
                generation: 2,
                revision: 3,
                ..rebase
            };
            c.request(scene, 35, 1, 4, 0.0);
            c.request(
                SampleKey {
                    revision: 4,
                    ..scene
                },
                35,
                1,
                4,
                0.0,
            );
            c.frame(false);
            c.frame(true);
            c.request(k, 35, 1, 4, 0.0);
            let json = c.snapshot();
            let o = &json["anchor_overlap"];
            assert_eq!(o["starting_previous_request_present"], true);
            for (group, requests, overlap, new) in [
                ("eligible_equal_key", 1, 35, 0),
                ("eligible_changed_key", 2, 63, 7),
                ("generation_changed", 1, 0, 35),
                ("ink_revision_changed", 1, 0, 35),
                ("cold_or_post_inactivity", 1, 0, 35),
            ] {
                assert_eq!(o[group]["requests"], requests);
                assert_eq!(o[group]["overlap_anchors"], overlap);
                assert_eq!(o[group]["new_anchors"], new);
            }
            c.anchor_overlap = None;
            c.reset();
            c.request(k, 35, 1, 4, 0.0);
            assert!(c.snapshot()["anchor_overlap"].is_null());
            assert_eq!(c.totals.requests, 1);
        }
        #[test]
        fn census_eligible_repeats_preserve_original_resident_and_partition_duration() {
            let mut c = Census::default();
            c.frame(true);
            c.frame(true); // A no-request frame is not a hit.
            c.request(key(), 35, 3, 6, 2.0);
            c.request(key(), 35, 3, 3, 6.0);
            assert_eq!(c.resident.unwrap().capacity, 6);
            assert_eq!(c.resident.unwrap().q, 35);
            assert_eq!(c.totals.predicted_hits, 1);
            assert_eq!(c.totals.predicted_misses, 1);
            assert_eq!(c.totals.matching_key_opportunities, 1);
            assert_eq!(c.totals.sample_total_ms, 8.0);
            assert_eq!(
                c.totals.predicted_miss_sample_ms + c.totals.predicted_hit_sample_ms,
                8.0
            );
            let json = c.snapshot();
            assert_eq!(json["sampling_ms_per_active_projected_rust_frame"], 4.0);
            assert_eq!(
                json["optimistic_remaining_sampling_ms_per_active_projected_rust_frame"],
                1.0
            );
            assert_eq!(json["optimistic_avoidable_sampling_fraction"], 0.75);
            assert_eq!(json["actual_retained_sample_bytes"], 0);
        }
        #[test]
        fn census_rejected_repeats_are_opportunities_not_hits() {
            let mut c = Census::default();
            c.request(key(), 35, 1, 4, 1.0);
            c.request(key(), 35, 1, 4, 2.0);
            assert!(c.resident.is_none());
            assert_eq!(c.totals.matching_key_opportunities, 1);
            assert_eq!(c.totals.predicted_hits, 0);
            assert_eq!(c.totals.capacity_rejected_admissions, 2);
            assert_eq!(
                c.totals
                    .exclusive_predicted_miss_reasons
                    .same_key_retention_ineligible,
                1
            );
            assert_eq!(c.totals.matching_key_sample_ms, 2.0);
        }
        #[test]
        fn census_empty_results_drop_observed_capacity_and_mismatch_invalidates() {
            for capacity in [0, 64] {
                let mut c = Census::default();
                c.request(key(), 35, 0, capacity, 0.0);
                c.request(key(), 35, 0, 128, 0.0);
                assert_eq!(c.resident.unwrap().capacity, 0);
                assert_eq!(c.resident.unwrap().bytes, 0);
                assert_eq!(c.totals.empty_predicted_hits, 1);
                c.request(key(), 35, 1, 1, 0.0);
                assert!(c.resident.is_none());
                assert_eq!(c.totals.invariant_failures, 1);
            }
        }
        #[test]
        fn census_field_changes_are_nonexclusive_and_misses_follow_precedence() {
            let mut c = Census::default();
            let mut k = key();
            c.request(k, 35, 2, 2, 0.0);
            k.generation += 1;
            k.revision += 1;
            k.origin[0] += 1;
            k.bounds[0][0] += 1;
            c.request(k, 28, 2, 2, 0.0);
            k.revision += 1;
            c.request(k, 28, 2, 2, 0.0);
            k.origin[0] += 1;
            c.request(k, 28, 2, 2, 0.0);
            k.bounds[0][0] += 1;
            c.request(k, 21, 2, 2, 0.0);
            let f = &c.totals.nonexclusive_previous_request_field_changes;
            assert_eq!(
                (
                    f.generation,
                    f.ink_revision,
                    f.integer_origin,
                    f.inclusive_bounds
                ),
                (1, 2, 2, 2)
            );
            let r = &c.totals.exclusive_predicted_miss_reasons;
            assert_eq!(
                (
                    r.cold_or_post_inactivity,
                    r.generation,
                    r.ink_revision,
                    r.integer_origin,
                    r.inclusive_bounds
                ),
                (1, 1, 1, 1, 1)
            );
            assert_eq!(
                r.cold_or_post_inactivity
                    + r.generation
                    + r.ink_revision
                    + r.integer_origin
                    + r.inclusive_bounds
                    + r.same_key_retention_ineligible,
                c.totals.predicted_misses
            );
        }
        #[test]
        fn census_warm_reset_inactivity_reentry_and_zero_denominators() {
            let mut c = Census::default();
            assert!(c.snapshot()["optimistic_avoidable_sampling_fraction"].is_null());
            assert!(c.snapshot()["sampling_ms_per_active_projected_rust_frame"].is_null());
            c.frame(true);
            assert_eq!(c.totals.requests, 0);
            c.request(key(), 35, 2, 4, 1.0);
            c.reset();
            assert!(c.totals.starting_resident_present);
            assert_eq!(
                c.totals.starting_modeled_retained_payload_bytes,
                4 * SEGMENT_BYTES
            );
            assert_eq!(c.totals.requests, 0);
            assert_eq!(c.totals.measurement_resets, 1);
            c.request(key(), 35, 2, 2, 1.0);
            assert_eq!(c.totals.predicted_hits, 1);
            c.frame(false);
            c.frame(false);
            assert_eq!(c.totals.inactivity_releases, 1);
            assert!(c.previous.is_none());
            assert!(c.resident.is_none());
            c.frame(true);
            c.request(key(), 35, 2, 2, 1.0);
            assert_eq!(
                c.totals
                    .exclusive_predicted_miss_reasons
                    .cold_or_post_inactivity,
                1
            );
            assert!(
                c.snapshot()["persistent_metadata_bytes_including_stage_totals"]
                    .as_u64()
                    .unwrap()
                    <= 4096
            );
        }
        #[test]
        fn census_rejects_invalid_length_and_capacity_bounds() {
            for (n, capacity) in [(2, 1), (34, 34)] {
                let mut c = Census::default();
                c.request(key(), 1, n, capacity, 0.0);
                assert!(c.resident.is_none());
                assert_eq!(c.totals.invariant_failures, 1);
            }
        }
        #[test]
        fn samples_are_bounded_and_percentiles_are_defined() {
            let mut samples = Samples::default();
            assert_eq!(samples.summary("test").p95_ms, None);
            for i in 0..5000 {
                samples.push(i as f64);
            }
            let summary = samples.summary("test");
            assert_eq!(summary.calls, 5000);
            assert_eq!(summary.total_ms, (0..5000).sum::<u64>() as f64);
            assert_eq!(summary.retained, LIMIT);
            assert_eq!(summary.max_ms, Some(4999.0));
            assert!(summary.p95_ms.unwrap() > 4700.0);
        }
    }
}

#[cfg(all(feature = "perf", target_arch = "wasm32"))]
pub use enabled::set_anchor_overlap;
#[cfg(feature = "perf")]
pub use enabled::{
    begin_frame, end_frame, fullmap_view, reset, settled_sample, snapshot, span, view,
};

#[cfg(not(feature = "perf"))]
pub struct Span;
#[cfg(not(feature = "perf"))]
#[inline]
pub fn span(_: Stage) -> Span {
    Span
}

#[inline]
pub fn timed<T>(stage: Stage, work: impl FnOnce() -> T) -> T {
    let _span = span(stage);
    work()
}
#[inline]
pub fn built(stage: Stage, mesh: bevy::prelude::Mesh) -> bevy::prelude::Mesh {
    #[cfg(feature = "perf")]
    enabled::record_mesh(stage, &mesh);
    #[cfg(not(feature = "perf"))]
    let _ = stage;
    mesh
}
