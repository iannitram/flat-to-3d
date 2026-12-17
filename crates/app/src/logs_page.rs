//! Pure Elm state, search/error filtering, clipboard copy, and diagnostics export for **Logs**.

use flat3d_inject::face::logs::is_error_line;

/// Visibility filter selected in the **Logs** tab header dropdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    /// Show every collected log line (newest first).
    #[default]
    All,
    /// Show only lines matching [`is_error_line`].
    Errors,
}

/// In-memory view-model state of the **Logs** tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogsState {
    /// Unfiltered log lines in newest-first order as delivered by [`Msg::Lines`].
    pub lines: Vec<String>,
    /// Active line filter (`Filter::All` by default); applied non-destructively by [`visible`].
    pub filter: Filter,
    /// Optional case-insensitive substring search filter.
    pub search: String,
    /// `true` while an explicit `Refresh` load request is in flight, preventing stacked loads.
    pub loading: bool,
    /// Error banner shown if loading or export failed; preserves previously loaded `lines`.
    pub error: Option<String>,
    /// Confirmation banner after exporting a diagnostics bundle.
    pub export_note: Option<String>,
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
    /// User updated the search query text input.
    SetSearch(String),
    /// User clicked `Copy` to place the currently visible lines onto the clipboard.
    CopyPressed,
    /// User clicked `Export Diagnostics` to save a diagnostics bundle.
    ExportPressed,
    /// Completion callback from exporting a diagnostics bundle.
    ExportDone(Result<String, String>),
}

/// Side effect requested by [`update`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Ask [`crate::engine`] to fetch fresh log lines off the UI thread.
    Load,
    /// Write the newline-joined visible log text to the desktop clipboard.
    Copy(String),
    /// Ask root `App` to assemble and write the full diagnostics bundle.
    ExportBundle,
}

/// Pure state transition for the **Logs** tab.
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
        Msg::SetSearch(query) => {
            state.search = query;
            None
        }
        Msg::CopyPressed => {
            let lines = visible(state);
            (!lines.is_empty()).then(|| {
                Action::Copy(lines.join(
                    "
",
                ))
            })
        }
        Msg::ExportPressed => {
            state.export_note = None;
            state.error = None;
            Some(Action::ExportBundle)
        }
        Msg::ExportDone(Ok(note)) => {
            state.export_note = Some(note);
            state.error = None;
            None
        }
        Msg::ExportDone(Err(error)) => {
            state.error = Some(error);
            None
        }
    }
}

/// Returns borrowed slices of `state.lines` matching `state.filter` and `state.search`.
pub fn visible(state: &LogsState) -> Vec<&str> {
    let query = state.search.trim().to_lowercase();
    state
        .lines
        .iter()
        .filter(|line| state.filter == Filter::All || is_error_line(line))
        .filter(|line| query.is_empty() || line.to_lowercase().contains(&query))
        .map(String::as_str)
        .collect()
}
