//! Pure Elm state, messages, actions, and transitions for the Stereo X-Ray comfort inspector.
//!
//! Manages comfort-ceiling selection, heatmap vs. L/R sync view mode, in-flight analysis state,
//! and recommended-depth actions without performing any I/O.

use flat3d_inject::stereo_xray::{XrayReport, DEFAULT_CEILING_DEG};

/// Minimum allowed far-plane comfort ceiling in degrees of visual angle.
pub const MIN_CEILING_DEG: f32 = 0.5;

/// Maximum allowed far-plane comfort ceiling in degrees of visual angle.
pub const MAX_CEILING_DEG: f32 = 2.0;

/// Visualization mode for the 24x14 Stereo X-Ray tile grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum XrayViewMode {
    /// Five-zone depth/comfort heatmap (`HudPlane`, `SafeDepth`, `NearLimit`, `Diverged`, `Mismatch`).
    #[default]
    Heatmap,
    /// Binary left/right synchronization map highlighting mismatched tiles.
    LrSync,
}

/// View-model state owned by the Stereo X-Ray card.
#[derive(Debug, Clone, PartialEq)]
pub struct XrayState {
    /// Most recent Stereo X-Ray analysis report, if any.
    pub report: Option<XrayReport>,
    /// Optional Steam AppID associated with the current analysis target.
    pub target_appid: Option<u32>,
    /// Selected far-plane comfort ceiling in degrees (`MIN_CEILING_DEG..=MAX_CEILING_DEG`).
    pub ceiling_deg: f32,
    /// Active tile-grid rendering mode.
    pub view_mode: XrayViewMode,
    /// `true` while an analysis request is in flight.
    pub busy: bool,
    /// Error message from the most recent failed analysis attempt.
    pub error: Option<String>,
}

impl Default for XrayState {
    fn default() -> Self {
        Self {
            report: None,
            target_appid: None,
            ceiling_deg: DEFAULT_CEILING_DEG,
            view_mode: XrayViewMode::default(),
            busy: false,
            error: None,
        }
    }
}

/// Messages handled by the Stereo X-Ray state machine.
#[derive(Debug, Clone, PartialEq)]
pub enum XrayMsg {
    /// User pressed Analyze for an optional target Steam AppID.
    AnalyzePressed(Option<u32>),
    /// Background analysis completed with either a report or an error string.
    Analyzed(Result<XrayReport, String>),
    /// User adjusted the comfort-ceiling slider.
    SetCeilingDeg(f32),
    /// User toggled between Heatmap and L/R Sync grid modes.
    SetViewMode(XrayViewMode),
    /// User pressed Apply Recommended Depth for the active target game.
    ApplyRecommendedDepth,
    /// User pressed Save Safe Preset for the active target game.
    SaveRecommendedPreset,
}

/// Declarative side-effect emitted by [`update`] for the engine worker to execute.
#[derive(Debug, Clone, PartialEq)]
pub enum XrayAction {
    /// Analyze the latest captured stereo frame with the given optional AppID and ceiling.
    AnalyzeLatest {
        appid: Option<u32>,
        ceiling_deg: f32,
    },
    /// Apply the recommended live depth to `appid`.
    ApplyDepth { appid: u32, depth: u32 },
    /// Save the recommended depth as a comfort-safe preset for `appid`.
    SaveSafePreset { appid: u32, depth: u32 },
}

/// Pure reducer applying one [`XrayMsg`] to [`XrayState`].
pub fn update(state: &mut XrayState, msg: XrayMsg) -> Option<XrayAction> {
    match msg {
        XrayMsg::AnalyzePressed(appid) => {
            if state.busy {
                return None;
            }
            state.busy = true;
            state.error = None;
            state.target_appid = appid;
            Some(XrayAction::AnalyzeLatest {
                appid,
                ceiling_deg: state.ceiling_deg,
            })
        }
        XrayMsg::Analyzed(Ok(report)) => {
            state.report = Some(report);
            state.busy = false;
            state.error = None;
            None
        }
        XrayMsg::Analyzed(Err(err)) => {
            state.busy = false;
            state.error = Some(err);
            None
        }
        XrayMsg::SetCeilingDeg(deg) => {
            state.ceiling_deg = if deg.is_nan() {
                DEFAULT_CEILING_DEG
            } else {
                deg.clamp(MIN_CEILING_DEG, MAX_CEILING_DEG)
            };
            None
        }
        XrayMsg::SetViewMode(mode) => {
            state.view_mode = mode;
            None
        }
        XrayMsg::ApplyRecommendedDepth => {
            let appid = state.target_appid?;
            let depth = state.report.as_ref().and_then(|r| r.recommended_depth)?;
            Some(XrayAction::ApplyDepth { appid, depth })
        }
        XrayMsg::SaveRecommendedPreset => {
            let appid = state.target_appid?;
            let depth = state.report.as_ref().and_then(|r| r.recommended_depth)?;
            Some(XrayAction::SaveSafePreset { appid, depth })
        }
    }
}
