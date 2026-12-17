//! Per-game stereo 3D presets (`Flat`, `Subtle`, `Balanced`, `Deep`, plus user-saved presets)
//! persisted atomically as `presets.json` under the Flat-to-3D config directory.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::api::ApiError;

/// File name of the JSON preset store inside the engine configuration directory.
pub const PRESETS_FILE: &str = "presets.json";

/// Fallback name used when a caller attempts to save a preset with an empty or blank name.
pub const DEFAULT_CUSTOM_NAME: &str = "Custom";

/// Named per-game stereo configuration capturing normalized depth (`0.0..=1.0`), 3D enablement,
/// and side-by-side output state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StereoPreset {
    /// User-visible preset name (for example `"Balanced"` or `"Cinema"`).
    pub name: String,
    /// Normalized stereo depth in `0.0..=1.0`, where `0.0` is flat and `1.0` is maximum depth.
    pub depth: f32,
    /// Whether in-game stereoscopic 3D rendering is enabled.
    pub stereo_3d: bool,
    /// Whether side-by-side (SBS) output is enabled.
    pub sbs: bool,
}

/// Returns the four curated built-in stereo presets: `"Flat"`, `"Subtle"`, `"Balanced"`, and
/// `"Deep"`.
pub fn builtin_presets() -> Vec<StereoPreset> {
    vec![
        StereoPreset {
            name: "Flat".to_string(),
            depth: 0.0,
            stereo_3d: false,
            sbs: true,
        },
        StereoPreset {
            name: "Subtle".to_string(),
            depth: 0.35,
            stereo_3d: true,
            sbs: true,
        },
        StereoPreset {
            name: "Balanced".to_string(),
            depth: 0.65,
            stereo_3d: true,
            sbs: true,
        },
        StereoPreset {
            name: "Deep".to_string(),
            depth: 1.0,
            stereo_3d: true,
            sbs: true,
        },
    ]
}

/// Persistent per-game collection of [`StereoPreset`] entries backed by `<config_dir>/presets.json`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetStore {
    #[serde(default)]
    games: BTreeMap<String, Vec<StereoPreset>>,
}

impl PresetStore {
    /// Loads `<config_dir>/presets.json`, returning [`Self::default`] when the file does not exist.
    pub fn load(config_dir: &Path) -> Result<Self, ApiError> {
        let path = config_dir.join(PRESETS_FILE);
        let Some(text) = crate::fsx::read_opt(&path)
            .map_err(|e| ApiError::new("io", &format!("{}: {e}", path.display())))?
        else {
            return Ok(Self::default());
        };
        serde_json::from_str(&text)
            .map_err(|e| ApiError::new("io", &format!("{}: {e}", path.display())))
    }

    /// Atomically persists the preset store to `<config_dir>/presets.json` via
    /// [`crate::fsx::write_atomic`].
    pub fn save(&self, config_dir: &Path) -> Result<(), ApiError> {
        let path = config_dir.join(PRESETS_FILE);
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|e| ApiError::new("io", &format!("{}: {e}", path.display())))?;
        text.push('\n');
        crate::fsx::write_atomic(&path, text.as_bytes())
            .map_err(|e| ApiError::new("io", &format!("{}: {e}", path.display())))
    }

    /// Returns the saved preset list for `game_id`, or [`builtin_presets`] if the game has no
    /// custom presets saved.
    pub fn for_game(&self, game_id: &str) -> Vec<StereoPreset> {
        match self.games.get(game_id) {
            Some(list) if !list.is_empty() => list.clone(),
            _ => builtin_presets(),
        }
    }

    /// Inserts or updates a preset for `game_id`.
    ///
    /// - Clamps `depth` into `0.0..=1.0` (treating `NaN` as `0.0`).
    /// - Trims `name` and falls back to `"Custom"` if empty.
    /// - Updates an existing preset with a case-insensitively matching name in place, or appends
    ///   the preset to the game's list.
    pub fn upsert(&mut self, game_id: &str, mut preset: StereoPreset) {
        let trimmed = preset.name.trim();
        preset.name = if trimmed.is_empty() {
            DEFAULT_CUSTOM_NAME.to_string()
        } else {
            trimmed.to_string()
        };
        preset.depth = if preset.depth.is_nan() {
            0.0
        } else {
            preset.depth.clamp(0.0, 1.0)
        };

        let list = self
            .games
            .entry(game_id.to_string())
            .or_insert_with(builtin_presets);
        if let Some(existing) = list
            .iter_mut()
            .find(|item| item.name.eq_ignore_ascii_case(&preset.name))
        {
            *existing = preset;
        } else {
            list.push(preset);
        }
    }

    /// Removes the preset matching `name` (case-insensitively) from `game_id`'s custom list.
    ///
    /// Returns `true` if a matching preset was removed, or `false` if none matched.
    pub fn delete(&mut self, game_id: &str, name: &str) -> bool {
        let target = name.trim();
        let Some(list) = self.games.get_mut(game_id) else {
            return false;
        };
        let Some(index) = list
            .iter()
            .position(|item| item.name.eq_ignore_ascii_case(target))
        else {
            return false;
        };
        list.remove(index);
        true
    }

    /// Removes any saved custom preset list for `game_id` so [`Self::for_game`] falls back to
    /// [`builtin_presets`].
    pub fn reset_game(&mut self, game_id: &str) {
        self.games.remove(game_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "flat3d-presets-{}-{}-{}",
            std::process::id(),
            crate::sys::unix_now(),
            name
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn builtin_presets_returns_four_curated_defaults() {
        let presets = builtin_presets();
        assert_eq!(presets.len(), 4);
        assert_eq!(
            presets[0],
            StereoPreset {
                name: "Flat".into(),
                depth: 0.0,
                stereo_3d: false,
                sbs: true,
            }
        );
        assert_eq!(
            presets[1],
            StereoPreset {
                name: "Subtle".into(),
                depth: 0.35,
                stereo_3d: true,
                sbs: true,
            }
        );
        assert_eq!(
            presets[2],
            StereoPreset {
                name: "Balanced".into(),
                depth: 0.65,
                stereo_3d: true,
                sbs: true,
            }
        );
        assert_eq!(
            presets[3],
            StereoPreset {
                name: "Deep".into(),
                depth: 1.0,
                stereo_3d: true,
                sbs: true,
            }
        );
    }

    #[test]
    fn load_returns_default_when_missing() {
        let dir = scratch("missing");
        let store = PresetStore::load(&dir).unwrap();
        assert_eq!(store, PresetStore::default());
        assert_eq!(store.for_game("steam:2651280"), builtin_presets());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = scratch("roundtrip");
        let mut store = PresetStore::default();
        store.upsert(
            "steam:2651280",
            StereoPreset {
                name: "Cinema".into(),
                depth: 0.8,
                stereo_3d: true,
                sbs: true,
            },
        );
        store.save(&dir).unwrap();

        let reloaded = PresetStore::load(&dir).unwrap();
        assert_eq!(reloaded, store);
        let list = reloaded.for_game("steam:2651280");
        assert_eq!(list.len(), 5);
        assert_eq!(list[4].name, "Cinema");
        assert_eq!(list[4].depth, 0.8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn upsert_clamps_depth_and_normalizes_empty_name() {
        let mut store = PresetStore::default();
        store.upsert(
            "steam:100",
            StereoPreset {
                name: "   ".into(),
                depth: 2.5,
                stereo_3d: true,
                sbs: true,
            },
        );
        store.upsert(
            "steam:100",
            StereoPreset {
                name: "Under".into(),
                depth: -0.4,
                stereo_3d: false,
                sbs: false,
            },
        );
        store.upsert(
            "steam:100",
            StereoPreset {
                name: "NotANumber".into(),
                depth: f32::NAN,
                stereo_3d: true,
                sbs: true,
            },
        );

        let list = store.for_game("steam:100");
        let custom = list.iter().find(|p| p.name == "Custom").unwrap();
        assert_eq!(custom.depth, 1.0);
        let under = list.iter().find(|p| p.name == "Under").unwrap();
        assert_eq!(under.depth, 0.0);
        let nan_preset = list.iter().find(|p| p.name == "NotANumber").unwrap();
        assert_eq!(nan_preset.depth, 0.0);
    }

    #[test]
    fn upsert_updates_existing_name_case_insensitively() {
        let mut store = PresetStore::default();
        store.upsert(
            "steam:42",
            StereoPreset {
                name: "balanced".into(),
                depth: 0.72,
                stereo_3d: true,
                sbs: false,
            },
        );
        let list = store.for_game("steam:42");
        assert_eq!(list.len(), 4);
        assert_eq!(list[2].name, "balanced");
        assert_eq!(list[2].depth, 0.72);
        assert!(!list[2].sbs);
    }

    #[test]
    fn delete_and_reset_game_behave_as_expected() {
        let mut store = PresetStore::default();
        assert!(!store.delete("steam:99", "Cinema"));

        store.upsert(
            "steam:99",
            StereoPreset {
                name: "Cinema".into(),
                depth: 0.5,
                stereo_3d: true,
                sbs: true,
            },
        );
        assert!(store.delete("steam:99", "cinema"));
        assert!(!store.delete("steam:99", "Cinema"));
        assert_eq!(store.for_game("steam:99").len(), 4);

        store.upsert(
            "steam:99",
            StereoPreset {
                name: "Balanced".into(),
                depth: 0.9,
                stereo_3d: true,
                sbs: true,
            },
        );
        assert_eq!(store.for_game("steam:99")[2].depth, 0.9);

        store.reset_game("steam:99");
        assert_eq!(store.for_game("steam:99"), builtin_presets());
    }
}
