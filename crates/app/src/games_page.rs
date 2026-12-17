//! Pure Elm state, messages, and transitions for the desktop app's **Games** tab.
//!
//! # Architectural Role
//!
//! Displays the user's installed games joined with Flat to 3D's stereo recipes (computed by
//! [`flat3d_inject::rows::game_rows`]), allowing the player in SteamOS Desktop Mode to:
//! - Filter the catalog by recipe status ([`desktop::ALL_GAMES_FILTER`] or a tier from
//!   [`flat3d_inject::status::STATUSES`]).
//! - Toggle each game's per-game **3D switch** on or off (persisted in `~/.config/flat3d/settings`;
//!   note there is intentionally *no* manual `Inject` button in the UI because `flat3d-run` applies
//!   routes automatically when Play is pressed with the glasses in 3D mode).
//! - Move each 3D-ready game's **depth slider** (3DS style, `0` is flat) and flip its live **3D**
//!   and **SBS** switches (`SPEC.md` M41, ruling 79), written to the game's per-game live control
//!   record so its running stereo route applies the change without a restart.
//! - Press **Undo** on a game to restore any modified game or Proton prefix files back to flat.
//!
//! # Purity Invariant
//!
//! Zero I/O happens here: [`update`] mutates [`GamesState`] and returns an optional [`Action`]
//! translated by [`crate::update`] into an [`crate::Effect`].

use flat3d_inject::face::desktop;
use flat3d_inject::rows::GameRow;

/// View-model state owned by the **Games** tab.
#[derive(Debug, Clone, PartialEq)]
pub struct GamesState {
    /// Current sorted, filtered game rows received from the engine.
    pub rows: Vec<GameRow>,
    /// Active status filter key ([`desktop::ALL_GAMES_FILTER`] by default, or one of
    /// `flat3d_inject::status::STATUSES`).
    pub filter: String,
    /// Latest load, switch-save, or undo error banner, cleared on the next successful load or undo press.
    pub error: Option<String>,
    /// Human-readable summary from the most recent completed `Undo` operation.
    pub note: Option<String>,
}

impl Default for GamesState {
    fn default() -> Self {
        Self {
            rows: vec![],
            filter: desktop::ALL_GAMES_FILTER.into(),
            error: None,
            note: None,
        }
    }
}

/// Messages handled by the **Games** page state machine.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// Result of an asynchronous `game_rows` query for the active filter.
    Rows(Result<Vec<GameRow>, String>),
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
}

/// Engine work requested by [`update`] in response to a [`Msg`].
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Write `appid`'s live 3D control change (depth, in-game 3D switch, and/or SBS switch) into
    /// its per-game control record (`SPEC.md` M41, ruling 79).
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
}

/// Applies one [`Msg`] to [`GamesState`] without performing I/O.
///
/// # State-Transition Invariants & Edge Cases
///
/// - **Stale-on-error preservation**: `Msg::Rows(Err(e))` records `state.error = Some(e)` while
///   keeping the previously loaded `state.rows` visible so a transient failure never blanks the UI.
/// - **Optimistic switch feedback**: `Msg::Switch` flips `row.switch_on` immediately in memory so
///   the toggler widget responds without lag, and still emits `Action::SetSwitch` even if `appid`
///   is not currently in `state.rows`. Once persisted, `App` receives `Message::SwitchSaved(Ok(()))`
///   and reloads rows so `plays_3d` and `flat_reason` stay consistent with the engine.
/// - **Post-undo refresh**: `Msg::UndoPressed` clears stale `note` and `error` banners immediately;
///   `Msg::UndoDone(Ok(summary))` stores `summary` in `state.note` and triggers `Action::LoadRows`
///   under the active `state.filter`.
/// - **Live control feedback (`SPEC.md` M41)**: `Msg::Depth`, `Msg::Stereo3d`, and `Msg::Sbs` each
///   update the matching row in memory so the slider and switches respond without lag, then return
///   one `Action::SetLiveControl`. The engine clamps the depth to the recipe's `depth-min`/
///   `depth-max` and bumps the record's change counter; `App` reloads rows once the write succeeds
///   so `depth`, `stereo_3d`, `sbs`, and `control_seq` stay engine-computed.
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
        Msg::Filter(filter) => {
            state.filter = filter.clone();
            Some(Action::LoadRows { filter })
        }
        Msg::Switch { appid, on } => {
            if let Some(row) = state.rows.iter_mut().find(|row| row.appid == appid) {
                row.switch_on = on;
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
    }
}
