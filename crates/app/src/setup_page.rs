//! Pure state and readiness-step projection for the Desktop Mode **Setup** tab.
//!
//! Converts the engine's read-only [`DoctorReport`] (`flat3d-inject doctor --json`) into a flat
//! checklist of [`Step`] items for [`crate::view_setup`], suppressing remediation `fix` strings on
//! passing checks while combining `detail — fix` on failing checks.

use flat3d_inject::api::DoctorReport;

/// Display-ready checklist row derived from a single [`flat3d_inject::api::DoctorCheck`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Short probe identifier (e.g. `"steam"`, `"system"`, `"pins"`).
    pub title: String,
    /// `true` when the check passed (`check.ok`).
    pub done: bool,
    /// Reserved flag for manual user steps that should not block [`all_done`].
    pub manual: bool,
    /// Human-readable status detail, joined with `check.fix` when `done == false`.
    pub hint: String,
}

/// Projects an optional [`DoctorReport`] into UI [`Step`] rows.
///
/// Returns an empty vector before the first `doctor` run so [`crate::view_setup`] can show
/// onboarding instructions for plugging in the glasses and switching to `3840x1080` 3D mode.
pub fn steps(report: Option<&DoctorReport>) -> Vec<Step> {
    let Some(report) = report else {
        return Vec::new();
    };
    report
        .checks
        .iter()
        .map(|check| {
            let hint = match (check.detail.is_empty(), check.fix.is_empty() || check.ok) {
                (false, true) => check.detail.clone(),
                (true, false) => check.fix.clone(),
                (false, false) => format!("{} — {}", check.detail, check.fix),
                (true, true) => String::new(),
            };
            Step {
                title: check.name.clone(),
                done: check.ok,
                manual: false,
                hint,
            }
        })
        .collect()
}

/// Returns `true` iff at least one automatic (`!manual`) step exists and every automatic step
/// succeeded.
pub fn all_done(steps: &[Step]) -> bool {
    let mut saw_automatic = false;
    for step in steps.iter().filter(|step| !step.manual) {
        saw_automatic = true;
        if !step.done {
            return false;
        }
    }
    saw_automatic
}

/// Setup command selector dispatched via [`crate::Effect::RunSetup`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupKind {
    /// Read-only `flat3d-inject doctor` probe suite.
    Doctor,
}

impl SetupKind {
    /// Exact CLI subcommand tokens passed to `flat3d-inject`.
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::Doctor => &["doctor"],
        }
    }
}

/// State owned by the Setup tab inside [`crate::App`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SetupState {
    /// Most recent `doctor` report (`Some` even when `report.ok == false` so failing checks show).
    pub report: Option<DoctorReport>,
    /// `true` while a `doctor` run is in flight; disables duplicate button clicks.
    pub busy: bool,
    /// Transport or JSON-parse error when `flat3d-inject` itself could not be invoked.
    pub error: Option<String>,
}

/// Events handled by [`update`] on the Setup tab.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// User clicked `Run doctor`.
    RunPressed(SetupKind),
    /// Background `doctor` run completed with either a parsed report or a transport error.
    Done(Result<DoctorReport, String>),
}

/// Side-effect request emitted by [`update`] and lifted into [`crate::Effect::RunSetup`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Execute `kind` via [`crate::engine`].
    RunSetup(SetupKind),
}

/// Pure reducer for the Setup tab: guards against overlapping runs while `busy`, stores completed
/// [`DoctorReport`]s, and clears stale transport errors on success.
pub fn update(state: &mut SetupState, msg: Msg) -> Option<Action> {
    match msg {
        Msg::RunPressed(kind) => {
            if state.busy {
                None
            } else {
                state.busy = true;
                Some(Action::RunSetup(kind))
            }
        }
        Msg::Done(Ok(report)) => {
            state.busy = false;
            state.report = Some(report);
            state.error = None;
            None
        }
        Msg::Done(Err(error)) => {
            state.busy = false;
            state.error = Some(error);
            None
        }
    }
}
