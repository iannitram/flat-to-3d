//! Steam's launch wrapper; preserve the original OS arguments and inherited env.

use flat3d_inject::paths::EnginePaths;
use flat3d_inject::wrapper::{run_with, ExecSpec};
use flat3d_inject::{exec::SystemRunner, sys};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::process::Command;

fn exec(argv: &[OsString], spec: &ExecSpec) -> io::Result<i32> {
    let Some((program, rest)) = argv.split_first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no game command",
        ));
    };
    let mut command = Command::new(program);
    command.args(rest).envs(spec.env.iter().cloned());
    for key in &spec.unset {
        command.env_remove(key);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    {
        command.status().map(|status| status.code().unwrap_or(1))
    }
}

fn main() {
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    let env: BTreeMap<_, _> = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let result = match EnginePaths::from_env(&env, sys::current_uid()) {
        Ok(paths) => {
            let now = sys::unix_now();
            let mut runner = SystemRunner;
            let lossy: Vec<String> = argv
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let (_, result) = run_with(
                &lossy,
                &env,
                &paths,
                std::process::id(),
                now,
                &mut runner,
                |planned| exec(&argv, &planned.command),
            );
            result
        }
        Err(error) => {
            eprintln!("flat3d-run: paths: {}: {}", error.code, error.message);
            let flat = ExecSpec {
                argv: Vec::new(),
                env: Vec::new(),
                unset: Vec::new(),
            };
            exec(&argv, &flat)
        }
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("flat3d-run: {error}");
            std::process::exit(1);
        }
    }
}
