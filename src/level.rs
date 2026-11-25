//! Validated authored levels: runtime-discovered on desktop, bundled for the web.
//! Both catalogs use the same JSON sources and validation.

use crate::world::{Cell, Terrain};
use bevy::prelude::Resource;
use serde::Deserialize;
use std::collections::HashSet;
#[cfg(not(target_arch = "wasm32"))]
use std::{fs, path::Path};

pub const MAX_AXIS: usize = 84;
pub const MAX_CELLS: usize = 5040;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelFile {
    id: String,
    name: String,
    order: u32,
    max_moves: u64,
    map: Vec<String>,
}

#[derive(Debug)]
pub struct Level {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub max_moves: u64,
    pub target: Cell,
    /// Inclusive authored rectangle, including walls, rebased to the spawn.
    pub bounds: [Cell; 2],
    pub terrain: Terrain,
}

impl Level {
    pub fn parse(json: &str) -> Result<Self, String> {
        let file: LevelFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if file.id.is_empty()
            || file.id.len() > 64
            || !file
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("id must be 1-64 lowercase ASCII letters, digits or hyphens".into());
        }
        if file.name.trim().is_empty()
            || file.name.chars().count() > 32
            || file.name.chars().any(char::is_control)
        {
            return Err("name must be 1-32 printable characters".into());
        }
        if !(1..=1024).contains(&file.max_moves) {
            return Err("max_moves must be between 1 and 1024".into());
        }
        let height = file.map.len();
        let width = file.map.first().map_or(0, String::len);
        if !(1..=MAX_AXIS).contains(&height) || !(1..=MAX_AXIS).contains(&width) {
            return Err(format!(
                "map dimensions must be between 1 and {MAX_AXIS} cells"
            ));
        }
        if width
            .checked_mul(height)
            .is_none_or(|cells| cells > MAX_CELLS)
        {
            return Err(format!(
                "map must contain at most {MAX_CELLS} bounding cells"
            ));
        }
        let mut floor = Vec::new();
        let mut spawn = None;
        let mut target = None;
        for (row, line) in file.map.iter().enumerate() {
            if line.len() != width {
                return Err("map rows must have equal width".into());
            }
            for (column, tile) in line.bytes().enumerate() {
                let cell = [column as i64, -(row as i64)];
                match tile {
                    b'#' => continue,
                    b'.' => {}
                    b'S' => {
                        if spawn.replace(cell).is_some() {
                            return Err("map must have exactly one S".into());
                        }
                    }
                    b'T' => {
                        if target.replace(cell).is_some() {
                            return Err("map must have exactly one T".into());
                        }
                    }
                    _ => return Err("map allows only # . S T".into()),
                }
                floor.push(cell);
            }
        }
        let spawn = spawn.ok_or("map needs one S")?;
        let target = target.ok_or("map needs one T")?;
        let rebase = |cell: Cell| [cell[0] - spawn[0], cell[1] - spawn[1]];
        let terrain = Terrain::fixed(floor.into_iter().map(rebase));
        let target = rebase(target);
        let bounds = [
            rebase([0, -(height as i64 - 1)]),
            rebase([width as i64 - 1, 0]),
        ];
        if !terrain.reachable_in_bounds([0, 0], target, bounds) {
            return Err("target must be reachable from S without crossing walls".into());
        }
        Ok(Self {
            id: file.id,
            name: file.name,
            order: file.order,
            max_moves: file.max_moves,
            target,
            bounds,
            terrain,
        })
    }
}

#[derive(Resource, Debug)]
pub struct Levels(pub Vec<Level>);

impl Levels {
    pub fn shipped() -> Result<Self, String> {
        #[cfg(target_arch = "wasm32")]
        {
            Self::bundled()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/levels"))
        }
    }

    #[cfg(any(target_arch = "wasm32", test))]
    fn bundled() -> Result<Self, String> {
        let sources: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/level_catalog.rs"));
        Self::from_sources(sources.iter().copied())
    }

    fn from_sources<'a>(
        sources: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, String> {
        let mut levels = Vec::new();
        let mut ids = HashSet::new();
        for (name, json) in sources {
            if levels.len() == 512 {
                return Err("level directory must contain 1-512 JSON files".into());
            }
            if json.len() > 65536 {
                return Err(format!("{name}: JSON exceeds 64 KiB"));
            }
            let level = Level::parse(json).map_err(|e| format!("{name}: {e}"))?;
            if !ids.insert(level.id.clone()) {
                return Err(format!("{name}: duplicate level id {}", level.id));
            }
            levels.push(level);
        }
        if levels.is_empty() {
            return Err("level directory must contain 1-512 JSON files".into());
        }
        levels.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        Ok(Self(levels))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(directory: &Path) -> Result<Self, String> {
        let mut paths = fs::read_dir(directory)
            .map_err(|e| format!("{}: {e}", directory.display()))?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
        paths.sort();
        if paths.is_empty() || paths.len() > 512 {
            return Err("level directory must contain 1-512 JSON files".into());
        }
        let mut sources = Vec::new();
        for path in paths {
            let size = fs::metadata(&path).map_err(|e| e.to_string())?.len();
            if size > 65536 {
                return Err(format!("{}: JSON exceeds 64 KiB", path.display()));
            }
            let json = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            sources.push((path.display().to_string(), json));
        }
        Self::from_sources(
            sources
                .iter()
                .map(|(name, json)| (name.as_str(), json.as_str())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(map: Vec<&str>) -> String {
        serde_json::json!({"id":"test", "name":"Test", "order":1, "max_moves":1, "map":map})
            .to_string()
    }

    fn rectangle(width: usize, height: usize) -> String {
        let mut rows = vec![vec![b'.'; width]; height];
        rows[0][0] = b'S';
        rows[height - 1][width - 1] = b'T';
        let rows: Vec<_> = rows
            .into_iter()
            .map(|row| String::from_utf8(row).unwrap())
            .collect();
        file(rows.iter().map(String::as_str).collect())
    }

    #[test]
    fn bundled_catalog_matches_desktop_discovery() {
        let bundled = Levels::bundled().unwrap();
        let desktop = Levels::shipped().unwrap();
        assert_eq!(bundled.0.len(), desktop.0.len());
        for (web, native) in bundled.0.iter().zip(&desktop.0) {
            assert_eq!(web.id, native.id);
            assert_eq!(web.name, native.name);
            assert_eq!(web.order, native.order);
            assert_eq!(web.max_moves, native.max_moves);
            assert_eq!(web.target, native.target);
            assert_eq!(web.bounds, native.bounds);
            for x in web.bounds[0][0]..=web.bounds[1][0] {
                for y in web.bounds[0][1]..=web.bounds[1][1] {
                    assert_eq!(web.terrain.blocked([x, y]), native.terrain.blocked([x, y]));
                }
            }
        }
    }

    #[test]
    fn bundled_sources_enforce_catalog_byte_and_identity_limits() {
        assert!(Levels::from_sources([]).unwrap_err().contains("1-512"));
        let json = file(vec!["ST"]);
        assert!(
            Levels::from_sources([("a", json.as_str()), ("b", json.as_str())])
                .unwrap_err()
                .contains("duplicate level id")
        );
        let oversized = " ".repeat(65537);
        assert!(
            Levels::from_sources([("a", oversized.as_str())])
                .unwrap_err()
                .contains("64 KiB")
        );
        let sources: Vec<_> = (0..513)
            .map(|i| {
                let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
                value["id"] = format!("map-{i}").into();
                (format!("map-{i}.json"), value.to_string())
            })
            .collect();
        assert!(
            Levels::from_sources(
                sources
                    .iter()
                    .map(|(name, json)| (name.as_str(), json.as_str()))
            )
            .unwrap_err()
            .contains("1-512")
        );
    }

    #[test]
    fn rectangle_envelope_preserves_budgets_and_accepts_both_rotations() {
        for (width, height) in [(84, 60), (60, 84), (64, 64), (84, 3), (3, 84)] {
            let json = rectangle(width, height);
            let level = Level::parse(&json).unwrap();
            let route = level
                .terrain
                .route_in_bounds([0, 0], level.target, level.bounds)
                .unwrap();
            assert_eq!(route.len(), width + height - 2);
            let mut at: Cell = [0, 0];
            for next in route {
                assert_eq!(at[0].abs_diff(next[0]) + at[1].abs_diff(next[1]), 1);
                assert!(!level.terrain.blocked(next));
                assert!((0..2).all(|axis| {
                    (level.bounds[0][axis]..=level.bounds[1][axis]).contains(&next[axis])
                }));
                at = next;
            }
            assert_eq!(at, level.target);
        }
        for (width, height) in [(85, 2), (2, 85), (84, 61), (61, 84), (71, 71)] {
            assert!(Level::parse(&rectangle(width, height)).is_err());
        }
        let mut value: serde_json::Value = serde_json::from_str(&rectangle(84, 60)).unwrap();
        value["max_moves"] = 1024.into();
        assert_eq!(Level::parse(&value.to_string()).unwrap().max_moves, 1024);
        value["max_moves"] = 1025.into();
        assert!(Level::parse(&value.to_string()).is_err());
    }

    #[test]
    fn winding_route_can_require_a_detour_beyond_the_old_radius() {
        let mut rows = vec![vec![b'#'; 84]; 60];
        rows[0].fill(b'.');
        rows[2].fill(b'.');
        rows[1][83] = b'.';
        rows[0][0] = b'S';
        rows[2][0] = b'T';
        let rows: Vec<_> = rows
            .into_iter()
            .map(|row| String::from_utf8(row).unwrap())
            .collect();
        let level = Level::parse(&file(rows.iter().map(String::as_str).collect())).unwrap();
        assert!(level.terrain.route([0, 0], level.target, 64).is_none());
        assert_eq!(
            level
                .terrain
                .route_in_bounds([0, 0], level.target, level.bounds)
                .unwrap()
                .len(),
            168
        );
    }

    #[test]
    fn discovery_keeps_byte_and_catalog_limits() {
        let directory = std::env::temp_dir().join(format!(
            "vimmer-level-limits-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let mut json = file(vec!["ST"]);
        json.extend(std::iter::repeat_n(' ', 65536 - json.len()));
        fs::write(directory.join("000.json"), &json).unwrap();
        assert!(Levels::load(&directory).is_ok());
        json.push(' ');
        fs::write(directory.join("000.json"), &json).unwrap();
        assert!(Levels::load(&directory).unwrap_err().contains("64 KiB"));
        for index in 0..512 {
            let mut value: serde_json::Value = serde_json::from_str(&file(vec!["ST"])).unwrap();
            value["id"] = format!("test-{index:03}").into();
            fs::write(
                directory.join(format!("{index:03}.json")),
                value.to_string(),
            )
            .unwrap();
        }
        assert_eq!(Levels::load(&directory).unwrap().0.len(), 512);
        fs::write(directory.join("512.json"), file(vec!["ST"])).unwrap();
        assert!(Levels::load(&directory).unwrap_err().contains("1-512"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn maps_rebase_spawn_to_zero_and_block_walls_and_the_outside() {
        let level = Level::parse(&file(vec!["#####", "#S.T#", "#####"])).unwrap();
        assert_eq!(level.target, [2, 0]);
        assert_eq!(level.bounds, [[-1, -1], [3, 1]]);
        assert!(!level.terrain.blocked([0, 0]));
        assert!(level.terrain.blocked([-1, 0]));
        assert!(level.terrain.blocked([100, 100]));
        assert_eq!(level.terrain.travel([0, 0], [1, 0], 9), [2, 0]);
    }

    #[test]
    fn malformed_ambiguous_and_unreachable_maps_fail_with_context() {
        for map in [
            vec![],
            vec![""],
            vec!["S"],
            vec!["T"],
            vec!["SST"],
            vec!["STT"],
            vec!["S?T"],
            vec!["S#T"],
            vec!["S.T", ".."],
        ] {
            assert!(Level::parse(&file(map)).is_err());
        }
        let mut json: serde_json::Value = serde_json::from_str(&file(vec!["ST"])).unwrap();
        json["max_moves"] = 0.into();
        assert!(Level::parse(&json.to_string()).is_err());
        json["max_moves"] = 1.into();
        json["typo"] = true.into();
        assert!(Level::parse(&json.to_string()).is_err());
    }

    #[test]
    fn discovery_rejects_empty_duplicate_and_invalid_catalogs_with_filenames() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("vimmer-level-test-{}-{nonce}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        assert!(Levels::load(&directory).is_err());
        let json = file(vec!["ST"]);
        fs::write(directory.join("a.json"), &json).unwrap();
        fs::write(directory.join("b.json"), &json).unwrap();
        assert!(
            Levels::load(&directory)
                .unwrap_err()
                .contains("duplicate level id")
        );
        fs::write(directory.join("b.json"), "not JSON").unwrap();
        let error = Levels::load(&directory).unwrap_err();
        assert!(error.contains("b.json"));
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn shipped_catalog_loads_in_stable_order_with_unique_ids() {
        let levels =
            Levels::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/levels")).unwrap();
        assert!(levels.0.len() >= 12);
        assert!(
            levels
                .0
                .windows(2)
                .all(|pair| (pair[0].order, &pair[0].id) < (pair[1].order, &pair[1].id))
        );
    }
}
