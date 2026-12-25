//! Pure Elm state, messages, and transitions for the desktop app's **Games** tab.
//!
//! Displays installed games joined with Flat to 3D's stereo recipes, supporting status filtering,
//! per-game 3D switches, M41 live controls (depth slider, 3D switch, SBS switch), per-game stereo
//! presets (save, apply, reset), and one-click `Undo`.

use flat3d_inject::face::desktop;
use flat3d_inject::presets::{builtin_presets, PresetStore, StereoPreset};
use flat3d_inject::rows::GameRow;
use std::collections::{BTreeMap, BTreeSet};

/// View-model state owned by the **Games** tab.
#[derive(Debug, Clone, PartialEq)]
pub struct GamesState {
    /// Current sorted, filtered game rows received from the engine.
    pub rows: Vec<GameRow>,
    /// Active status filter key ([`desktop::WORKS_NOW_FILTER`] by default, `#553`).
    pub filter: String,
    /// Per-game stereo preset store loaded from `~/.config/flat3d/presets.json`.
    pub presets: PresetStore,
    /// Draft preset name inputs keyed by Steam appid.
    pub preset_drafts: BTreeMap<u32, String>,
    /// Cards whose `Advanced` disclosure row (Presets, X-Ray, Undo) is expanded.
    pub expanded_advanced: BTreeSet<u32>,
    /// Latest load, switch-save, preset, or undo error banner.
    pub error: Option<String>,
    /// Human-readable summary from the most recent completed `Undo` or preset action.
    pub note: Option<String>,
}

impl Default for GamesState {
    fn default() -> Self {
        Self {
            rows: vec![],
            filter: desktop::WORKS_NOW_FILTER.into(),
            presets: PresetStore::default(),
            preset_drafts: BTreeMap::new(),
            expanded_advanced: BTreeSet::new(),
            error: None,
            note: None,
        }
    }
}

impl GamesState {
    /// Returns the active preset list for `appid` (custom presets or engine builtins).
    pub fn presets_for(&self, appid: u32) -> Vec<StereoPreset> {
        let key = desktop::steam_preset_key(appid);
        let list = self.presets.for_game(&key);
        if list.is_empty() {
            builtin_presets()
        } else {
            list
        }
    }
}

/// Messages handled by the **Games** page state machine.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// Result of an asynchronous `game_rows` query for the active filter.
    Rows(Result<Vec<GameRow>, String>),
    /// Result of loading the persisted [`PresetStore`].
    PresetsLoaded(Result<PresetStore, String>),
    /// User selected a different status filter in the dropdown pick-list.
    Filter(String),
    /// User toggled the 3D switch for `appid` to `on`.
    Switch {
        /// Target Steam application ID.
        appid: u32,
        /// Desired switch state.
        on: bool,
    },
    /// User clicked the `Undo` button for `appid`.
    UndoPressed(u32),
    /// Result of an asynchronous `undo_game` execution carrying its `UndoResult::summary`.
    UndoDone(Result<String, String>),
    /// User moved `appid`'s depth slider to `depth` (`SPEC.md` M41, ruling 79).
    Depth {
        /// Target Steam application ID.
        appid: u32,
        /// New depth value (`0` is flat), clamped by the engine to the recipe's range.
        depth: u32,
    },
    /// User flipped `appid`'s live in-game 3D switch to `on`.
    Stereo3d {
        /// Target Steam application ID.
        appid: u32,
        /// Desired in-game 3D switch state.
        on: bool,
    },
    /// User flipped `appid`'s live side-by-side (SBS) switch to `on`.
    Sbs {
        /// Target Steam application ID.
        appid: u32,
        /// Desired SBS switch state.
        on: bool,
    },
    /// User clicked a stereo preset chip to apply its depth/3D/SBS values live.
    ApplyPreset {
        /// Target Steam application ID.
        appid: u32,
        /// Preset to apply.
        preset: StereoPreset,
    },
    /// User edited the new-preset name text field for `appid`.
    PresetDraftChanged {
        /// Target Steam application ID.
        appid: u32,
        /// Current text input value.
        name: String,
    },
    /// User clicked Save Preset for `appid`, storing its current depth/3D/SBS values.
    SavePreset(u32),
    /// User clicked Reset Presets for `appid`, restoring builtin defaults.
    ResetPresets(u32),
    /// User clicked Stereo X-Ray for `appid` to analyze its latest Steam screenshot.
    AnalyzeGame(u32),
    /// User toggled the `Advanced` disclosure section on `appid`'s card (`#553`).
    ToggleAdvanced(u32),
    /// User clicked `Play` on `appid`'s card (`#553`).
    PlayPressed(u32),
}

/// Engine work requested by [`update`] in response to a [`Msg`].
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Reload the game table using `filter`.
    LoadRows {
        /// Status filter slug.
        filter: String,
    },
    /// Persist `appid`'s 3D switch setting (`on`).
    SetSwitch {
        /// Target Steam application ID.
        appid: u32,
        /// Desired switch state.
        on: bool,
    },
    /// Revert all recorded Flat to 3D changes for `appid`.
    Undo(u32),
    /// Write `appid`'s live 3D control change into its per-game control record (`SPEC.md` M41).
    SetLiveControl {
        /// Target Steam application ID.
        appid: u32,
        /// New depth slider value (`None` leaves the current depth unchanged).
        depth: Option<u32>,
        /// New in-game 3D switch state (`None` leaves it unchanged).
        stereo_3d: Option<bool>,
        /// New SBS switch state (`None` leaves it unchanged).
        sbs: Option<bool>,
    },
    /// Persist the updated [`PresetStore`] to disk.
    SavePresets(PresetStore),
    /// Open the Stereo X-Ray panel and analyze the latest Steam screenshot for `appid`.
    AnalyzeGame(u32),
    /// Launch `appid` via Steam (`steam://rungameid/<appid>`).
    PlayGame(u32),
}

/// Converts a normalized `0.0..=1.0` preset depth ratio into a row's `[depth_min, depth_max]` range.
fn preset_depth_for_row(row: &GameRow, ratio: f32) -> u32 {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let span = row.depth_max.saturating_sub(row.depth_min) as f32;
    row.depth_min
        .saturating_add((span * clamped).round() as u32)
        .min(row.depth_max)
}

/// Converts a row's current integer depth into a normalized `0.0..=1.0` ratio.
fn row_depth_ratio(row: &GameRow) -> f32 {
    let span = row.depth_max.saturating_sub(row.depth_min);
    if span == 0 {
        0.0
    } else {
        (row.depth.saturating_sub(row.depth_min) as f32 / span as f32).clamp(0.0, 1.0)
    }
}

/// Applies one [`Msg`] to [`GamesState`] without performing I/O.
pub fn update(state: &mut GamesState, msg: Msg) -> Option<Action> {
    match msg {
        Msg::Rows(Ok(rows)) => {
            state.rows = rows;
            state.error = None;
            None
        }
        Msg::Rows(Err(error)) => {
            state.error = Some(error);
            None
        }
        Msg::PresetsLoaded(Ok(store)) => {
            state.presets = store;
            None
        }
        Msg::PresetsLoaded(Err(error)) => {
            state.error = Some(error);
            None
        }
        Msg::Filter(filter) => {
            state.filter = filter.clone();
            Some(Action::LoadRows { filter })
        }
        Msg::Switch { appid, on } => {
            if let Some(row) = state.rows.iter_mut().find(|row| row.appid == appid) {
                row.switch_on = on;
                row.stereo_3d = on;
            }
            Some(Action::SetSwitch { appid, on })
        }
        Msg::UndoPressed(appid) => {
            state.note = None;
            state.error = None;
            Some(Action::Undo(appid))
        }
        Msg::UndoDone(Ok(summary)) => {
            state.note = Some(summary);
            Some(Action::LoadRows {
                filter: state.filter.clone(),
            })
        }
        Msg::UndoDone(Err(error)) => {
            state.error = Some(error);
            None
        }
        Msg::Depth { appid, depth } => {
            if let Some(row) = state.rows.iter_mut().find(|row| row.appid == appid) {
                row.depth = depth;
            }
            Some(Action::SetLiveControl {
                appid,
                depth: Some(depth),
                stereo_3d: None,
                sbs: None,
            })
        }
        Msg::Stereo3d { appid, on } => {
            if let Some(row) = state.rows.iter_mut().find(|row| row.appid == appid) {
                row.stereo_3d = on;
            }
            Some(Action::SetLiveControl {
                appid,
                depth: None,
                stereo_3d: Some(on),
                sbs: None,
            })
        }
        Msg::Sbs { appid, on } => {
            if let Some(row) = state.rows.iter_mut().find(|row| row.appid == appid) {
                row.sbs = on;
            }
            Some(Action::SetLiveControl {
                appid,
                depth: None,
                stereo_3d: None,
                sbs: Some(on),
            })
        }
        Msg::ApplyPreset { appid, preset } => {
            let depth = if let Some(row) = state.rows.iter_mut().find(|row| row.appid == appid) {
                let d = preset_depth_for_row(row, preset.depth);
                row.depth = d;
                row.stereo_3d = preset.stereo_3d;
                row.sbs = preset.sbs;
                d
            } else {
                let safe = if preset.depth.is_finite() {
                    preset.depth.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (safe * 100.0).round() as u32
            };
            Some(Action::SetLiveControl {
                appid,
                depth: Some(depth),
                stereo_3d: Some(preset.stereo_3d),
                sbs: Some(preset.sbs),
            })
        }
        Msg::PresetDraftChanged { appid, name } => {
            state.preset_drafts.insert(appid, name);
            None
        }
        Msg::SavePreset(appid) => {
            let row = state.rows.iter().find(|row| row.appid == appid)?;
            let draft = state.preset_drafts.remove(&appid).unwrap_or_default();
            let preset = StereoPreset {
                name: draft,
                depth: row_depth_ratio(row),
                stereo_3d: row.stereo_3d,
                sbs: row.sbs,
            };
            let key = desktop::steam_preset_key(appid);
            state.presets.upsert(&key, preset);
            Some(Action::SavePresets(state.presets.clone()))
        }
        Msg::ResetPresets(appid) => {
            let key = desktop::steam_preset_key(appid);
            state.presets.reset_game(&key);
            state.preset_drafts.remove(&appid);
            Some(Action::SavePresets(state.presets.clone()))
        }
        Msg::AnalyzeGame(appid) => Some(Action::AnalyzeGame(appid)),
        Msg::ToggleAdvanced(appid) => {
            if !state.expanded_advanced.remove(&appid) {
                state.expanded_advanced.insert(appid);
            }
            None
        }
        Msg::PlayPressed(appid) => Some(Action::PlayGame(appid)),
    }
}
