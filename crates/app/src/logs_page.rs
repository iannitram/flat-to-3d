//! Pure Elm state, error-line filtering, and clipboard action logic for the **Logs** tab.
//!
//! # Architectural Role
//!
//! Gives Desktop Mode users a live-updating diagnostic view of merged engine activity (up to 500
//! newest-first lines gathered by `engine.rs` from `~/.local/state/flat3d/` and active run records
//! in `$XDG_RUNTIME_DIR/flat3d/runs/`), with a two-mode filter (`All` vs `Errors`) and a one-click
//! `Copy` button that copies *only* the currently visible filtered lines for bug reports.
//!
//! # Purity & Gate Invariant
//!
//! This file performs zero filesystem work and never invokes the engine's log loader directly
//! (`crates/app/tests/logs_page.rs` enforces both `step_app_io` and absence of direct loader calls
//! on this file's source text). Instead, [`update`] emits [`Action::Load`] or [`Action::Copy`],
//! and uses the pure predicate [`flat3d_inject::face::logs::is_error_line`] so both faces classify
//! error lines identically.

use flat3d_inject::face::logs::is_error_line;

/// Visibility filter selected in the **Logs** tab header dropdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    /// Show every collected log line (newest first).
    #[default]
    All,
    /// Show only lines matching [`is_error_line`] (case-insensitive `"error"`, `"failed"`,
    /// `"could not"`, `"refused"`, `"not found"`, or `"exec:"`).
    Errors,
}

/// In-memory view-model state of the **Logs** tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogsState {
    /// Unfiltered log lines in newest-first order as delivered by [`Msg::Lines`].
    pub lines: Vec<String>,
    /// Active line filter (`Filter::All` by default); applied non-destructively by [`visible`].
    pub filter: Filter,
    /// `true` while an explicit `Refresh` load request is in flight, preventing stacked loads.
    pub loading: bool,
    /// Error banner shown if loading failed; preserves previously loaded `lines`.
    pub error: Option<String>,
}

/// Messages handled by [`update`] on the **Logs** tab.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// User clicked the `Refresh` button.
    Refresh,
    /// Worker completed loading newest-first log lines.
    Lines(Vec<String>),
    /// Worker failed to resolve paths or load logs.
    Failed(String),
    /// User switched between `All` and `Errors` in the filter pick-list.
    SetFilter(Filter),
    /// User clicked `Copy` to place the currently visible lines onto the clipboard.
    CopyPressed,
}

/// Side effect requested by [`update`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Ask [`crate::engine`] to fetch fresh log lines off the UI thread.
    Load,
    /// Write the newline-joined visible log text to the desktop clipboard.
    Copy(String),
}

/// Pure state transition for the **Logs** tab.
///
/// # Edge Cases & Invariants
///
/// - **Debounced manual refresh**: `Msg::Refresh` is a no-op (`None`) while `state.loading` is
///   already `true`.
/// - **Non-destructive filtering**: `Msg::SetFilter` updates `state.filter` without reloading from
///   disk because `state.lines` always holds the full unfiltered tail.
/// - **Empty copy suppression**: `Msg::CopyPressed` returns `None` when [`visible`] is empty
///   (for instance, when `Filter::Errors` is active and there are zero error lines) so clicking
///   `Copy` on an empty view never overwrites the user's clipboard with an empty string.
pub fn update(state: &mut LogsState, msg: Msg) -> Option<Action> {
    match msg {
        Msg::Refresh if state.loading => None,
        Msg::Refresh => {
            state.loading = true;
            Some(Action::Load)
        }
        Msg::Lines(lines) => {
            state.lines = lines;
            state.error = None;
            state.loading = false;
            None
        }
        Msg::Failed(error) => {
            state.error = Some(error);
            state.loading = false;
            None
        }
        Msg::SetFilter(filter) => {
            state.filter = filter;
            None
        }
        Msg::CopyPressed => {
            let lines = visible(state);
            (!lines.is_empty()).then(|| Action::Copy(lines.join("\n")))
        }
    }
}

/// Returns borrowed slices of `state.lines` matching `state.filter`, preserving newest-first order.
pub fn visible(state: &LogsState) -> Vec<&str> {
    state
        .lines
        .iter()
        .filter(|line| state.filter == Filter::All || is_error_line(line))
        .map(String::as_str)
        .collect()
}
