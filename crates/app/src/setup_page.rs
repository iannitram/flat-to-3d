//! Pure state and readiness-step projection for the Desktop Mode **Setup** tab.
//!
//! Converts the engine's read-only [`DoctorReport`] into a flat checklist of [`Step`] items for
//! [`crate::view_setup`], delegating hint wording formatting to
//! [`flat3d_inject::face::desktop::format_step_hint`].

use flat3d_inject::api::DoctorReport;
use flat3d_inject::face::desktop;

/// Display-ready checklist row derived from a single [`flat3d_inject::api::DoctorCheck`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Short probe identifier (for example `steam`, `system`, `pins`, or `glasses`).
    pub title: String,
    /// `true` when the check passed (`check.ok`).
    pub done: bool,
    /// Reserved flag for manual user steps that should not block [`all_done`].
    pub manual: bool,
    /// Human-readable status detail formatted by [`desktop::format_step_hint`].
    pub hint: String,
}

/// Projects an optional [`DoctorReport`] into UI [`Step`] rows.
///
/// Returns an empty vector before the first `doctor` run so [`crate::view_setup`] can show
/// engine-supplied onboarding instructions for plugging in the glasses and switching to
/// `3840x1080` 3D mode.
pub fn steps(report: Option<&DoctorReport>) -> Vec<Step> {
    let Some(report) = report else {
        return Vec::new();
    };
    report
        .checks
        .iter()
        .map(|check| Step {
            title: check.name.clone(),
            done: check.ok,
            manual: false,
            hint: desktop::format_step_hint(check.ok, &check.detail, &check.fix),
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

/// Setup diagnostic selector dispatched via [`crate::Effect::RunSetup`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupKind {
    /// Read-only in-process `doctor` readiness probe suite.
    Doctor,
}

/// State owned by the Setup tab inside [`crate::App`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SetupState {
    /// Most recent `doctor` report (`Some` even when `report.ok == false` so failing checks show).
    pub report: Option<DoctorReport>,
    /// `true` while a `doctor` run is in flight; disables duplicate button clicks.
    pub busy: bool,
    /// Path-resolution or decode error when `doctor` could not complete.
    pub error: Option<String>,
}

/// Events handled by [`update`] on the Setup tab.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// User clicked `Run doctor`.
    RunPressed(SetupKind),
    /// Background `doctor` run completed with either a [`DoctorReport`] or an error string.
    Done(Result<DoctorReport, String>),
}

/// Side-effect request emitted by [`update`] and lifted into [`crate::Effect::RunSetup`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Execute `kind` via [`crate::engine`].
    RunSetup(SetupKind),
}

/// Pure reducer for the Setup tab: guards against overlapping runs while `busy`, stores completed
/// [`DoctorReport`]s, and clears stale errors on success.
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
