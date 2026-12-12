use super::{Command, Ctx};
use crate::{
    api::{ApiError, StatusReport},
    catalog,
    paths::EnginePaths,
    NotBuilt,
};

pub fn run(cmd: &Command, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let value = match cmd {
        Command::List => serde_json::to_value(list(ctx.paths)?),
        Command::Status => serde_json::to_value(status()),
        _ => return Err(NotBuilt("cli::engine::run (WP-01)").into()),
    };
    value.map_err(|error| ApiError::new("command-failed", &error.to_string()))
}

fn list(paths: &EnginePaths) -> Result<Vec<crate::api::Game>, ApiError> {
    Ok(catalog::catalog(paths)?.games)
}

fn status() -> StatusReport {
    StatusReport {
        glasses: "not-connected".into(),
        message: "Glasses state detection lands in X2 (#431).".into(),
    }
}
