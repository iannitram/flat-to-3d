use flat3d_inject::api::DoctorReport;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub title: String,
    pub done: bool,
    pub manual: bool,
    pub hint: String,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupKind {
    Doctor,
}

impl SetupKind {
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::Doctor => &["doctor"],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SetupState {
    pub report: Option<DoctorReport>,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    RunPressed(SetupKind),
    Done(Result<DoctorReport, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    RunSetup(SetupKind),
}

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
